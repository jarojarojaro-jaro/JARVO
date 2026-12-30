"""Komendy po „/” w panelu (hq/plugin/komendy.py, docs/HQ.md „Komendy”): komenda czy zwykły tekst (wektory wspólne
z 33-komendy.js), komenda nigdy nie idzie do agenta (409 `komenda` na trasie wiadomości), `/model` (lista z bramy,
wybór sesji w ciele `/v1/runs`, `--global` przez zapis profilu, omp przez model.json skrzynki), `/new` (rotacja sesji),
`/stop`, `/usage`, nieznana i niedostępna komenda, powtórka z tym samym kluczem; z atrapą bramy i prawdziwym silnikiem;
`/compact` i komendy skrzynki omp, licznik rozmowy (`GET /rozmowy/{id}/licznik`) i `/context`."""
from __future__ import annotations

import asyncio
import json
import secrets
import sqlite3
from pathlib import Path
from types import SimpleNamespace

import pytest

pytest.importorskip("fastapi")
pytest.importorskip("httpx")

from fastapi import APIRouter  # noqa: E402

import test_silnik_rozmow as T  # noqa: E402

M, P, czekaj = T.M, T.P, T.czekaj
K = M.komendy
WEKTORY = json.loads((Path(__file__).resolve().parent / "data" / "komendy.json").read_text(encoding="utf-8"))


# ----------------------------------------------------------------------------------------------- komenda czy tekst

@pytest.mark.parametrize("tekst,oczekiwane", WEKTORY["komendy"])
def test_komenda_rozpoznana(tekst, oczekiwane):
    assert K.parsuj(tekst) == tuple(oczekiwane)


@pytest.mark.parametrize("tekst", WEKTORY["tekst"])
def test_zwykly_tekst_to_nie_komenda(tekst):
    assert K.parsuj(tekst) is None


def test_katalog_hermesa_dzialajace_najpierw_reszta_rejestru_z_powodem():
    rejestr = [{"nazwa": "new", "aliasy": ["reset"], "opis_en": "x"}, {"nazwa": "retry", "aliasy": [], "opis_en": "Retry"},
               {"nazwa": "commands", "aliasy": [], "opis_en": "Browse"}]
    kat = K.katalog("hermes", rejestr)
    nazwy = [c["nazwa"] for c in kat]
    assert nazwy[:5] == ["model", "new", "stop", "usage", "status"] and nazwy.count("new") == 1
    assert "commands" not in nazwy                       # alias /help panelu, nie druga pozycja
    retry = next(c for c in kat if c["nazwa"] == "retry")
    assert not retry["dziala"] and not retry["panel"] and retry["powod"]
    compact = next(c for c in kat if c["nazwa"] == "compact")
    assert not compact["dziala"] and "kompresji" in compact["powod"] and "compress" in compact["aliasy"]
    assert next(c for c in kat if c["nazwa"] == "context")["dziala"]
    omp = {c["nazwa"]: c for c in K.katalog("omp", rejestr, [{"nazwa": "compact", "opis": "x"},
                                                              {"nazwa": "export", "opis": "Eksport sesji"}])}
    assert "retry" not in omp and not omp["new"]["dziala"] and omp["model"]["dziala"] and omp["compact"]["dziala"]
    assert omp["export"]["dziala"] and not omp["export"]["panel"]       # komenda zgłoszona przez skrzynkę


def test_znajdz_model():
    d = K.dostawcy_bramy({"providers": [
        {"slug": "openai-codex", "name": "OpenAI Codex", "is_current": True, "models": ["gpt-5.4", "gpt-5.4-mini"]},
        {"slug": "openrouter", "name": "OpenRouter", "models": ["openai/gpt-5.4", "anthropic/claude-opus-5"]},
        {"slug": "custom:lan", "name": "LAN", "models": ["qwen"], "total_models": 40},
        {"slug": "anthropic", "name": "Anthropic", "models": ["claude-opus-5"], "authenticated": False},
        {"slug": "nous", "name": "Nous", "models": [], "source": "canonical"},
        {"slug": "moa", "name": "Mixture of Agents", "models": ["default"], "source": "virtual", "authenticated": True},
        {"slug": "commandcode", "name": "commandcode", "models": ["deepseek/deepseek-v4-flash"], "source": "user-config",
         "is_user_defined": True, "api_url": ""},
        {"slug": "local-ai", "name": "local-ai", "models": ["qwen3"], "source": "user-config", "is_user_defined": True,
         "api_url": "http://127.0.0.1:18080/v1"}]})
    # bez wylogowanych, szkieletów, wirtualnego MoA i bloku modeli bez adresu (1.12: tylko podłączeni dostawcy)
    assert [x["slug"] for x in d] == ["openai-codex", "openrouter", "custom:lan", "local-ai"]
    assert [x["slug"] for x in K.dostawcy_bramy({"providers": [
        {"slug": "moa", "name": "Mixture of Agents", "models": ["default"], "is_current": True}]})] == ["moa"]
    assert K.znajdz_model(d, "GPT-5.4")[0] == {"model": "gpt-5.4", "provider": "openai-codex", "nazwa": "OpenAI Codex"}
    assert K.znajdz_model(d, "openrouter/openai/gpt-5.4")[0]["provider"] == "openrouter"   # dostawca/model
    assert K.znajdz_model(d, "openai/gpt-5.4")[0]["provider"] == "openrouter"              # nazwa z ukośnikiem
    assert K.znajdz_model(d, "opus")[0]["model"] == "anthropic/claude-opus-5"
    wybor, kandydaci = K.znajdz_model(d, "gpt")
    assert wybor is None and len(kandydaci) == 3
    assert K.znajdz_model(d, "llama-70b", "custom:lan")[0] == {"model": "llama-70b", "provider": "custom:lan", "nazwa": "LAN"}
    assert K.znajdz_model(d, "nie-ma")[0] is None and K.znajdz_model(d, "nie-ma")[1] == []


def test_argumenty_modelu():
    a = K.argumenty_modelu("opus --provider anthropic --global")
    assert (a.cel, a.dostawca, a.globalnie, a.bledy) == ("opus", "anthropic", True, [])
    assert K.argumenty_modelu("x --once").bledy == ["--once"]
    assert K.argumenty_modelu("--provider=openrouter").dostawca == "openrouter"


# ----------------------------------------------------------------------------------------------- trasy z silnikiem

@pytest.fixture
def swiat(tmp_path):
    s = T.Swiat(tmp_path)
    s.zapisy = []
    router = APIRouter(route_class=M.ochrona.Trasa)
    wyk = K.Wykonawca(m=M, rejestr=lambda: [{"nazwa": "retry", "aliasy": [], "opis_en": "Retry"}],
                      zapis_globalny=lambda profil, dostawca, model: s.zapisy.append((profil, dostawca, model)),
                      okno=lambda profil, wybrany: {"model": (wybrany or {}).get("model") or "gpt-5.4",
                                                    "provider": "openai-codex", "okno": 100_000})
    s.wyk = wyk
    K.dolacz(router, m=M, trasy=T.trasy, silnik=lambda: s.sil, agenci=s.agenci, hub=s.hub, log=s.logi.append, wykonawca=wyk)
    s.k.app.include_router(router, prefix=P)
    yield s
    s.zamknij()


def _komenda(s, tekst: str, watek: str | None = None, **kw) -> dict:
    r = s.k.post(f"{P}/komendy", json={"tekst": tekst, "klucz": kw.pop("klucz", secrets.token_hex(6)), "watek": watek, **kw})
    assert r.status_code == 200, r.text
    return r.json()


def _watek_po_turze(s, tekst: str = "cześć") -> tuple[str, dict]:
    odp = s.nowy(tekst)
    s.do_stanu(odp["przebiegi"][0]["id"], "gotowe")
    return odp["watek"]["id"], odp


def test_wiadomosc_z_komenda_nie_idzie_do_agenta(swiat):
    wid, _ = _watek_po_turze(swiat)
    przed = len(swiat.brama.runs())
    for tekst in ("/model opus", "  /new", "@teste2ea /stop", "/nieznana"):
        r = swiat.wyslij(wid, tekst)
        assert r.status_code == 409 and r.json()["blad"]["kod"] == "komenda", (tekst, r.text)
    r = swiat.k.post(f"{P}/rozmowy", json={"wiadomosc": {"tekst": "/model", "klucz": secrets.token_hex(6)}})
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "komenda"
    r = swiat.wyslij(wid, "//model to zwykły tekst")                          # „//” = wiadomość do agenta
    assert r.status_code == 202
    swiat.do_stanu(r.json()["przebiegi"][0]["id"], "gotowe")
    assert len(swiat.brama.runs()) == przed + 1


def test_model_lista_zmiana_sesji_i_cialo_przebiegu(swiat):
    wid, _ = _watek_po_turze(swiat)
    odp = _komenda(swiat, "/model", wid)
    w = odp["wynik"]
    assert w["ok"] and "gpt-5.4" in w["wynik"] and "domyślny agenta" in w["wynik"] and "Nous" not in w["wynik"]
    assert {(x["provider"], x["model"]) for x in w["wybor"]} == {("openai-codex", "gpt-5.4"), ("openai-codex", "gpt-5.4-mini"),
                                                                 ("anthropic", "claude-opus-5"), ("anthropic", "claude-sonnet-5")}
    assert next(x for x in w["wybor"] if x["model"] == "gpt-5.4")["biezacy"]
    wpis = odp["wpis"]
    assert wpis["rodzaj"] == "system" and wpis["dane"]["typ"] == "komenda" and wpis["dane"]["polecenie"] == "/model"
    assert any(d["wpis"]["id"] == wpis["id"] for _t, d in swiat.ramki("watek.wpis"))

    w = _komenda(swiat, "/model opus", wid)["wynik"]
    assert w["ok"] and "claude-opus-5" in w["wynik"]
    assert swiat.sil.db.model_czlonka(wid, "jarvo") == {"model": "claude-opus-5", "provider": "anthropic"}
    r = swiat.wyslij(wid, "dalej")
    assert r.status_code == 202
    pid = r.json()["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "gotowe")
    cialo = swiat.brama.runs("jarvo")[-1]["cialo"]
    assert (cialo["model"], cialo["provider"]) == ("claude-opus-5", "anthropic")
    assert "Model tej rozmowy" not in json.dumps(cialo["input"], ensure_ascii=False)   # wynik komendy poza kontekstem
    assert swiat.p(pid)["payload"]["model"] == {"model": "claude-opus-5", "provider": "anthropic"}

    w = _komenda(swiat, "/model gpt", wid)["wynik"]                          # kilka pasuje: wybór zamiast zgadywania
    assert not w["ok"] and len(w["wybor"]) == 2
    w = _komenda(swiat, "/model gpt-5.4", wid)["wynik"]                      # domyślny agenta: wybór rozmowy znika
    assert w["ok"] and swiat.sil.db.model_czlonka(wid, "jarvo") is None
    r = swiat.wyslij(wid, "jeszcze")
    swiat.do_stanu(r.json()["przebiegi"][0]["id"], "gotowe")
    assert "model" not in swiat.brama.runs("jarvo")[-1]["cialo"]


def test_model_global_i_bez_rozmowy(swiat):
    w = _komenda(swiat, "/model sonnet")["wynik"]                            # ekran startu: bez wątku
    assert not w["ok"] and "--global" in w["wynik"]
    odp = _komenda(swiat, "/model claude-sonnet-5 --global", agent="jarvo")
    assert odp["wynik"]["ok"] and odp["wpis"] is None
    assert swiat.zapisy == [(swiat.home / "profiles" / "jarvo", "anthropic", "claude-sonnet-5")]
    assert not _komenda(swiat, "/model x --once")["wynik"]["ok"]


def test_new_zaczyna_nowa_sesje(swiat):
    wid, _ = _watek_po_turze(swiat)
    stara = swiat.sil.db.czlonek(wid, "jarvo")["sesja_tip"]
    w = _komenda(swiat, "/new", wid)["wynik"]
    assert w["ok"] and "Nowa sesja" in w["wynik"]
    nowa = swiat.sil.db.czlonek(wid, "jarvo")["sesja_tip"]
    assert nowa != stara and nowa.startswith(f"jarvo_{wid}_jarvo_n")
    assert [x["powod"] for x in swiat.sil.db.sesje_watku(wid, agent="jarvo")] == ["start", "rotacja"]
    assert swiat.brama.sesja("jarvo", nowa)
    r = swiat.wyslij(wid, "od nowa")
    swiat.do_stanu(r.json()["przebiegi"][0]["id"], "gotowe")
    assert swiat.brama.runs("jarvo")[-1]["cialo"]["session_id"] == nowa


def test_stop_i_usage(swiat):
    wid, _ = _watek_po_turze(swiat)
    assert "Nic teraz nie pracuje" in _komenda(swiat, "/stop", wid)["wynik"]["wynik"]
    r = swiat.wyslij(wid, "[wolno:6] długa praca")
    pid = r.json()["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "pracuje")
    w = _komenda(swiat, "/stop", wid)["wynik"]
    assert w["ok"] and "Zatrzymuję" in w["wynik"]
    swiat.do_stanu(pid, "zatrzymane")
    w = _komenda(swiat, "/usage", wid)["wynik"]
    assert w["ok"] and "1 tur" in w["wynik"]           # atrapa: usage tylko z ukończonej tury (1 + 1 token)
    w = _komenda(swiat, "/status", wid)["wynik"]
    assert w["ok"] and "gpt-5.4" in w["wynik"] and "Nic teraz nie pracuje" in w["wynik"]


def test_nieznana_niedostepna_i_powtorka(swiat):
    wid, _ = _watek_po_turze(swiat)
    w = _komenda(swiat, "/foo", wid)["wynik"]
    assert not w["ok"] and "Nie znam komendy" in w["wynik"]
    w = _komenda(swiat, "/retry", wid)["wynik"]                              # z rejestru Hermesa: powód zamiast ciszy
    assert not w["ok"] and "terminalu" in w["wynik"] and "Telegram" not in w["wynik"]
    w = _komenda(swiat, "/compact", wid)["wynik"]
    assert not w["ok"] and "kompresji" in w["wynik"]
    klucz = secrets.token_hex(6)
    a = _komenda(swiat, "/help", wid, klucz=klucz)
    b = _komenda(swiat, "/help", wid, klucz=klucz)
    assert a["wpis"]["id"] == b["wpis"]["id"] and "/model" in a["wynik"]["wynik"]
    komendy = [x for x in swiat.sil.db.wpisy(wid) if (x.get("dane") or {}).get("typ") == "komenda"]
    assert len(komendy) == 4
    assert swiat.k.post(f"{P}/komendy", json={"tekst": "zwykły tekst", "klucz": secrets.token_hex(6)}).status_code == 422
    kat = swiat.k.get(f"{P}/komendy", params={"watek": wid}).json()
    assert kat["zaplecze"] == "hermes" and kat["agent"] == "jarvo" and kat["komendy"][0]["nazwa"] == "model"
    assert swiat.k.get(f"{P}/komendy", headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403


# ----------------------------------------------------------------------------------------------- omp

def _wpis_omp(tmp_path):
    sesje = tmp_path / "sesje"
    sesje.mkdir()
    linie = [{"type": "session", "id": "s1", "version": 3},
             {"type": "message", "id": "a", "parentId": None, "message": {
                 "role": "assistant", "provider": "anthropic", "model": "claude-opus-5",
                 "usage": {"input": 10, "output": 20, "cacheRead": 100, "cacheWrite": 5, "cost": {"total": 0.25}}}},
             {"type": "message", "id": "b", "parentId": "a", "message": {
                 "role": "assistant", "provider": "anthropic", "model": "claude-sonnet-5",
                 "usage": {"input": 1, "output": 2, "cacheRead": 300, "cacheWrite": 0, "cost": {"total": 0.05}}}}]
    (sesje / "2026_abcdef-1234.jsonl").write_text("\n".join(json.dumps(x) for x in linie) + "\n", encoding="utf-8")
    return M.omp_sesje.Wpis(klucz="op", nazwa="Operator", skrzynka=tmp_path / "skrzynka", sesje=sesje,
                            sesja="abcdef-1234", omp_arg=["--no-context-files", "--model", "anthropic/claude-sonnet-5"])


def test_omp_model_usage_i_niedostepne(tmp_path):
    w = _wpis_omp(tmp_path)
    modele = [{"model": "anthropic/claude-opus-5", "provider": "anthropic", "nazwa": "Claude Opus 5"},
              {"model": "anthropic/claude-sonnet-5", "provider": "anthropic", "nazwa": "Claude Sonnet 5"},
              {"model": "commandcode/opus-mini", "provider": "commandcode", "nazwa": "Opus mini"}]
    wyk = K.Wykonawca(m=M, lista_omp=lambda: modele, rejestr=lambda: [])
    k = K.Kontekst(sil=None, watek=None, agent="op", nazwa="Operator", zaplecze="omp", wpis_omp=w)
    run = lambda tekst: asyncio.run(wyk.wykonaj(k, *K.parsuj(tekst))).dane()  # noqa: E731

    d = run("/model")
    assert d["ok"] and "anthropic/claude-sonnet-5" in d["wynik"] and len(d["wybor"]) == 3
    d = run("/model opus")                                                     # dwa pasują: wybór
    assert not d["ok"] and len(d["wybor"]) == 2
    d = run("/model claude-opus-5")
    assert d["ok"] and M.omp_sesje.model_skrzynki(w) == "anthropic/claude-opus-5"
    assert M.omp_sesje.argumenty_tury(w) == ["--no-context-files", "--model", "anthropic/claude-opus-5"]
    run("/model anthropic/claude-sonnet-5")                                   # model z omp_arg: wybór panelu znika
    assert M.omp_sesje.model_skrzynki(w) == "" and M.omp_sesje.argumenty_tury(w) == w.omp_arg

    s = M.omp_sesje.podsumowanie_sesji(w)
    assert (s["odpowiedzi"], s["wejscie"], s["wyjscie"], s["kontekst"], s["model"]) == (2, 11, 22, 301, "claude-sonnet-5")
    assert round(s["koszt"], 2) == 0.30
    k.watek = {"id": "w_x"}
    k.sil = type("S", (), {"db": type("D", (), {"przebiegi_watku": lambda self, wid, aktywne=False: []})()})()
    d = run("/usage")
    assert d["ok"] and "2 odpowiedzi" in d["wynik"] and "$0.30" in d["wynik"]
    for tekst, slowo in (("/new", "sesje.json"), ("/model x --global", "omp_arg")):
        d = run(tekst)
        assert not d["ok"] and slowo in d["wynik"], tekst


def test_omp_compact_komendy_skrzynki_i_licznik(tmp_path, monkeypatch):
    """`/compact` (alias `/compress`) i komendy zgłoszone przez skrzynkę idą do skrzynki sesji omp (`komenda` +
    `wynik_komendy`); dłuższa niż `czekaj_s` zwraca `trwa`, a wynik przychodzi przez `po_czasie` (podmienia wpis);
    licznik i `/context` z `omp_sesje.licznik`."""
    w = _wpis_omp(tmp_path)
    om = M.omp_sesje
    wyniki, komendy = {}, []
    monkeypatch.setattr(om, "komenda", lambda w_, nazwa, args, klucz: komendy.append((nazwa, args, klucz)) or {"nowy": True},
                        raising=False)
    monkeypatch.setattr(om, "wynik_komendy", lambda w_, klucz: wyniki.get(klucz, {"stan": "pracuje", "wynik": "", "blad": None}),
                        raising=False)
    monkeypatch.setattr(om, "komendy_omp", lambda w_: [{"nazwa": "compact", "opis": "x"}, {"nazwa": "export", "opis": "Eksport"}],
                        raising=False)
    monkeypatch.setattr(om, "licznik", lambda w_: {"model": "anthropic/claude-opus-5", "kontekst": 50_000, "okno": 200_000,
                                                   "procent": 25.0, "wejscie": 10, "wyjscie": 20, "cache_odczyt": 100,
                                                   "cache_zapis": 5, "koszt": 0.3, "czas": 1.0}, raising=False)
    wyk = K.Wykonawca(m=M, lista_omp=lambda: [], rejestr=lambda: [], czekaj_s=0.3, odstep_s=0.05, maks_s=2)
    zadania, po = [], []
    sil = SimpleNamespace(rejestr=SimpleNamespace(zadanie=lambda coro: zadania.append(asyncio.ensure_future(coro))))
    k = K.Kontekst(sil=sil, watek={"id": "w_x"}, agent="op", nazwa="Operator", zaplecze="omp", wpis_omp=w, klucz="kC1",
                   po_czasie=po.append)

    async def scenariusz():
        wyniki["kC1"] = {"stan": "gotowe", "wynik": "Kontekst skompresowany: było 120 000 tokenów, jest 20 000.", "blad": None,
                         "kompresja": {"przed": 120_000, "po": 20_000, "procent": 10.0}}
        d1 = (await wyk.wykonaj(k, *K.parsuj("/compress skup się na GPU"))).dane()
        k.klucz = "kC2"
        d2 = (await wyk.wykonaj(k, *K.parsuj("/compact"))).dane()          # dłużej niż czekaj_s: trwa, wynik przez po_czasie
        k.klucz = "kC2b"
        d2b = (await wyk.wykonaj(k, *K.parsuj("/compact"))).dane()         # drugie kliknięcie w trakcie: bez drugiej kompresji
        wyniki["kC2"] = {"stan": "blad", "wynik": "", "blad": "lock held"}
        await asyncio.gather(*zadania)
        k.klucz, wyniki["kC3"] = "kC3", {"stan": "gotowe", "wynik": "plik.md", "blad": None}
        d3 = (await wyk.wykonaj(k, *K.parsuj("/export"))).dane()
        pomoc = (await wyk.wykonaj(k, "help", "")).dane()
        return d1, d2, d2b, d3, pomoc, await wyk.licznik(k), (await wyk.wykonaj(k, "context", "")).dane()

    d1, d2, d2b, d3, pomoc, lic, ctx = asyncio.run(scenariusz())
    assert komendy[0] == ("compact", "skup się na GPU", "kC1")
    assert d1["ok"] and d1["wynik"].count("skompresowany") == 1 and d1["kompresja"] == {"przed": 120_000, "po": 20_000, "procent": 10.0}
    assert d1["wynik_en"] == "Context compacted: 120 000 → 20 000 tokens." and "trwa" not in d1
    assert d2["ok"] and d2["trwa"] is True and "trwa" in d2["wynik"] and len(po) == 1
    assert "już trwa" in d2b["wynik"] and [c[2] for c in komendy].count("kC2b") == 0
    assert not po[0].ok and "lock held" in po[0].dane()["wynik"]
    assert komendy[2][0] == "export" and "plik.md" in d3["wynik"] and "/export" in pomoc["wynik"]
    assert lic["zaplecze"] == "omp" and lic["procent"] == 25.0 and lic["okno"] == 200_000 and not lic["szacunek"]
    assert ctx["ok"] and "50 000" in ctx["wynik"] and "25%" in ctx["wynik"] and "$0.30" in ctx["wynik"]
    assert "—" not in json.dumps([d1, d2, d3, pomoc, ctx], ensure_ascii=False)
    # 29.11: wybór z panelu działa od następnej tury, a stopka od razu pokazuje model tej tury (nie ostatniej odpowiedzi)
    om.ustaw_model_skrzynki(w, "anthropic/claude-opus-5-5")
    lic2 = asyncio.run(wyk.licznik(k))
    assert lic2["model"] == "anthropic/claude-opus-5-5" and lic2["kontekst"] == 50_000


def test_omp_effort_i_fast_w_model_json(tmp_path, monkeypatch):
    """omp: `/effort` przyjmuje poziomy modelu z katalogu omp (`thinking` + `off`) i zapisuje je w model.json skrzynki
    (obok modelu), `/fast` przełącza; licznik bierze okno z katalogu, gdy skrzynka go nie zna."""
    w = _wpis_omp(tmp_path)
    (tmp_path / "skrzynka").mkdir()
    katalog = [{"model": "anthropic/claude-sonnet-5", "provider": "anthropic", "nazwa": "Sonnet", "okno": 1_000_000,
                "myslenie": ["low", "high", "max"]}]
    wyk = K.Wykonawca(m=M, lista_omp=lambda: katalog, rejestr=lambda: [])
    k = K.Kontekst(sil=None, watek={"id": "w_x"}, agent="op", nazwa="Operator", zaplecze="omp", wpis_omp=w)
    assert asyncio.run(wyk.opcje(k))["poziomy"] == ["off", "low", "high", "max"]
    run = lambda tekst: asyncio.run(wyk.wykonaj(k, *K.parsuj(tekst))).dane()  # noqa: E731
    lic = asyncio.run(wyk.licznik(k))
    assert lic["model"] == "anthropic/claude-sonnet-5" and lic["okno"] == 1_000_000 and lic["procent"] == 0.0
    assert lic["poziomy"] == ["off", "low", "high", "max"]
    assert not run("/effort medium")["ok"]                                    # sonnet w katalogu: low, high, max
    assert run("/effort high")["ok"] and M.omp_sesje.opcje_skrzynki(w)["myslenie"] == "high"
    assert run("/fast")["ok"] and M.omp_sesje.opcje_skrzynki(w)["fast"] is True
    assert asyncio.run(wyk.licznik(k))["wysilek"] == "high"
    assert run("/fast off")["ok"] and M.omp_sesje.opcje_skrzynki(w) == {"myslenie": "high", "fast": False}
    o = asyncio.run(wyk.opcje(k))
    assert o["poziomy"] == ["off", "low", "high", "max"] and o["modele"][0]["biezacy"]
    assert o["grupy"] == [{"slug": "anthropic", "nazwa": "Claude", "rodzaj": "subskrypcja"}]   # wybierak dzieli na subskrypcje


def test_licznik_w_duzym_watku_pomija_innych_i_nadzor(swiat):
    wid, odp = _watek_po_turze(swiat)
    db = swiat.sil.db
    p = odp["przebiegi"][0]
    db.zmien_przebieg(p["id"], uzycie={"input_tokens": 105}, kroki=[{"tekst": "x" * 100000}])
    for kto, rola, ile in (("jarvo", "rozmowa", 20), ("jarvo", "nadzor", 800), ("inna", "rozmowa", 500)):
        db.dodaj_przebieg(watek_id=wid, agent=kto, rola=rola, lancuch_id=p["id"], stan="gotowe",
                          uzycie={"input_tokens": ile})
    assert swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]["wejscie"] == 125


def test_licznik_i_context_hermes(swiat):
    """Licznik rozmowy z Hermesem: liczniki i koszt z wierszy `sessions` rodowodu członka (większe niż suma `usage`
    przebiegów), kontekst szacowany z treści sesji, okno z metadanych modelu; tylko z panelu."""
    wid, _ = _watek_po_turze(swiat)
    d = swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]
    assert d["zaplecze"] == "hermes" and d["szacunek"] and d["wejscie"] == 1 and d["wyjscie"] == 1 and d["kontekst"] > 0
    assert d["model"] == "gpt-5.4" and d["okno"] == 100_000 and d["procent"] == round(100 * d["kontekst"] / 100_000, 1)
    sid = swiat.sil.db.czlonek(wid, "jarvo")["sesja_tip"]
    c = sqlite3.connect(swiat.home / "profiles" / "jarvo" / "state.db")
    c.execute("UPDATE sessions SET input_tokens = 500, cache_read_tokens = 70, estimated_cost_usd = 0.12 WHERE id = ?", (sid,))
    c.commit()
    c.close()
    d = swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]
    assert (d["wejscie"], d["wyjscie"], d["cache_odczyt"], d["koszt"]) == (500, 1, 70, 0.12)
    assert swiat.k.get(f"{P}/rozmowy/{wid}/licznik", headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403
    assert swiat.k.get(f"{P}/rozmowy/w_nie_ma/licznik").status_code == 404
    w = _komenda(swiat, "/ctx", wid)["wynik"]
    assert w["ok"] and "≈" in w["wynik"] and "100 000" in w["wynik"] and "$0.12" in w["wynik"]


def test_licznik_w_trybie_lekkim_liczy_sesje_lekkiego_i_okno_serwera(swiat, monkeypatch):
    """13.12 czysta instalacja z modelem lokalnym w trybie lekkim: stopka pokazywała 0 tokenów z 131 072, bo licznik
    czytał sesje pełnego profilu i okno z metadanych; tura szła w profilu lekkim, a serwer miał okno 65 536."""
    import shutil
    wid, _ = _watek_po_turze(swiat)
    sid = swiat.sil.db.czlonek(wid, "jarvo")["sesja_tip"]
    lekki = swiat.home / "profiles" / M.przebiegi.PROFIL_LEKKI
    lekki.mkdir(parents=True, exist_ok=True)
    shutil.copy2(swiat.home / "profiles" / "jarvo" / "state.db", lekki / "state.db")
    c = sqlite3.connect(lekki / "state.db")
    c.execute("UPDATE messages SET content = ? WHERE session_id = ?", ("x" * 4000, sid))
    ile = c.execute("SELECT COUNT(*) FROM messages WHERE session_id = ? AND active = 1 AND compacted = 0", (sid,)).fetchone()[0]
    c.commit()
    c.close()
    swiat.sil.db.dodaj_sesje_profilu(wid, M.przebiegi.PROFIL_LEKKI, sid)
    monkeypatch.setattr(swiat.sil, "tryb_watku", lambda w, a="jarvo": {"tryb": "lekki", "okno": 65536,
                                                                         "okno_uruchomione": 65536})
    swiat.wyk._okna.clear()
    d = swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]
    assert ile > 0 and d["okno"] == 65536 and d["kontekst"] >= 1000 * ile
    assert d["procent"] == round(100 * d["kontekst"] / 65536, 1) and d["tryb"]["tryb"] == "lekki"


def test_licznik_kontekstu_bierze_prawdziwe_tokeny_ostatniego_wywolania(swiat, monkeypatch):
    """21.12: licznik pokazywał 356 tys. (znaki/4, bez instrukcji, narzędzi i obrazów), a Hermes wysyłał 695 tys.;
    prawdziwe tokeny wejścia ostatniego wywołania z agent.log wygrywają, szacunek zostaje tylko bez wywołania."""
    wid, _ = _watek_po_turze(swiat)
    sid = swiat.sil.db.czlonek(wid, "jarvo")["sesja_tip"]
    monkeypatch.setattr(swiat.sil, "tryb_watku", lambda w, a="jarvo": {"tryb": "pelny"})
    swiat.wyk._okna.clear()
    szac = swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]
    assert szac["szacunek"] is True
    log = swiat.home / "profiles" / "jarvo" / "logs" / "agent.log"
    log.parent.mkdir(parents=True, exist_ok=True)
    log.write_text(f"2026-12-21 17:11:22,501 INFO [{sid}] agent.conversation_loop: API call #155: model=m "
                   f"provider=p in=695313 out=500 total=695813 latency=168.7s\n"
                   f"2026-12-21 17:11:23,000 INFO [inna_sesja] agent.conversation_loop: API call #9: model=m "
                   f"provider=p in=12 out=1 total=13 latency=1.0s\n", encoding="utf-8")
    d = swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]
    assert (d["kontekst"], d["szacunek"]) == (695313, False)


def test_licznik_po_zmianie_trybu_sumuje_koszt_i_zuzycie_obu_rodowodow(swiat, monkeypatch):
    """Zmiana trybu pełny <-> lekki bierze kontekst z aktywnego profilu, ale sumuje koszt i tokeny z obu
    rodowodów (jarvo i jarvo-lekki), więc licznik nie traci kosztu i nie cofa zużycia."""
    import shutil
    wid, _ = _watek_po_turze(swiat)
    sid_pelny = swiat.sil.db.czlonek(wid, "jarvo")["sesja_tip"]

    # Sesja pełnego profilu: 1000 wejścia, 250 wyjścia, 100/50 cache, 0.12 USD, 4000 znaków (kontekst 1000)
    db_pelny = swiat.home / "profiles" / "jarvo" / "state.db"
    c = sqlite3.connect(db_pelny)
    c.execute("UPDATE sessions SET input_tokens = 1000, output_tokens = 250, cache_read_tokens = 100, "
              "cache_write_tokens = 50, estimated_cost_usd = 0.12, actual_cost_usd = 0 WHERE id = ?", (sid_pelny,))
    c.execute("DELETE FROM messages WHERE session_id = ?", (sid_pelny,))
    c.execute("INSERT INTO messages (session_id, role, content, timestamp, active, compacted) VALUES (?, 'user', ?, 1.0, 1, 0)",
              (sid_pelny, "p" * 4000))
    c.commit()
    c.close()

    tryb = {"val": {"tryb": "pelny"}}
    monkeypatch.setattr(swiat.sil, "tryb_watku", lambda w, a="jarvo": tryb["val"])
    swiat.wyk._okna.clear()

    d0 = swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]
    assert (d0["kontekst"], d0["wejscie"], d0["wyjscie"], d0["cache_odczyt"], d0["cache_zapis"], d0["koszt"]) == (
        1000, 1000, 250, 100, 50, 0.12)

    # Przełączenie na tryb lekki jeszcze przed pierwszą turą w jarvo-lekki
    tryb["val"] = {"tryb": "lekki", "okno": 65536, "okno_uruchomione": 65536}
    d1 = swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]
    assert d1["kontekst"] == 0
    assert (d1["wejscie"], d1["wyjscie"], d1["cache_odczyt"], d1["cache_zapis"], d1["koszt"]) == (
        1000, 250, 100, 50, 0.12)

    # Tura w profilu lekkim: osobna sesja (300 wejścia, 80 wyjścia, 20/10 cache, 0.03 USD, 800 znaków = kontekst 200)
    lekki = swiat.home / "profiles" / M.przebiegi.PROFIL_LEKKI
    lekki.mkdir(parents=True, exist_ok=True)
    db_lekki = lekki / "state.db"
    shutil.copy2(db_pelny, db_lekki)
    sid_lekki = "s_lekki_rodowod"
    c = sqlite3.connect(db_lekki)
    c.execute("UPDATE sessions SET id = ?, input_tokens = 300, output_tokens = 80, cache_read_tokens = 20, "
              "cache_write_tokens = 10, estimated_cost_usd = 0, actual_cost_usd = 0.03 WHERE id = ?", (sid_lekki, sid_pelny))
    c.execute("UPDATE messages SET session_id = ?, content = ? WHERE session_id = ?", (sid_lekki, "l" * 800, sid_pelny))
    c.commit()
    c.close()
    swiat.sil.db.dodaj_sesje_profilu(wid, M.przebiegi.PROFIL_LEKKI, sid_lekki)

    d2 = swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]
    assert d2["kontekst"] == 200 and d2["okno"] == 65536
    assert (d2["wejscie"], d2["wyjscie"], d2["cache_odczyt"], d2["cache_zapis"], d2["koszt"]) == (
        1300, 330, 120, 60, 0.15)

    # Powrót na tryb pełny: kontekst wraca do pełnego profilu, koszt i tokeny dalej obejmują oba rodowody
    tryb["val"] = {"tryb": "pelny"}
    d3 = swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]
    assert d3["kontekst"] == 1000
    assert (d3["wejscie"], d3["wyjscie"], d3["cache_odczyt"], d3["cache_zapis"], d3["koszt"]) == (
        1300, 330, 120, 60, 0.15)



def test_effort_fast_i_opcje_stopki_hermes(swiat):
    """`/effort` (alias `/thinking`, `/reasoning`) i `/fast` dla członka rozmowy z Hermesem: wybór w `meta` rozmowy,
    przebieg wysyła go w `model_options` ciała `/v1/runs`; licznik i `GET /rozmowy/{id}/opcje` (stopka) pokazują
    bieżący wysiłek, poziomy i modele z bramy."""
    wid, _ = _watek_po_turze(swiat)
    w = _komenda(swiat, "/effort", wid)["wynik"]
    assert w["ok"] and "domyślny" in w["wynik"] and "`xhigh`" in w["wynik"]
    assert not _komenda(swiat, "/effort bardzo", wid)["wynik"]["ok"]
    assert _komenda(swiat, "/thinking high", wid)["wynik"]["ok"]
    assert not _komenda(swiat, "/fast on", wid)["wynik"]["ok"]            # atrapa: model bez trybu szybkiego
    assert _komenda(swiat, "/fast off", wid)["wynik"]["ok"]
    r = swiat.wyslij(wid, "dalej")
    swiat.do_stanu(r.json()["przebiegi"][0]["id"], "gotowe")
    cialo = swiat.brama.runs("jarvo")[-1]["cialo"]
    assert cialo["model_options"] == {"reasoning_effort": "high", "fast": False} and "model" not in cialo
    d = swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]
    assert (d["wysilek"], d["fast"], d["fast_dostepny"]) == ("high", False, False)
    o = swiat.k.get(f"{P}/rozmowy/{wid}/opcje").json()["opcje"]
    assert o["wysilek"] == "high" and "max" in o["poziomy"] and any(m["model"] == "gpt-5.4" for m in o["modele"])
    assert d["poziomy"] == o["poziomy"]
    assert _komenda(swiat, "/reasoning domyslny", wid)["wynik"]["ok"] and _komenda(swiat, "/fast domyslny", wid)["wynik"]["ok"]
    r = swiat.wyslij(wid, "jeszcze")
    swiat.do_stanu(r.json()["przebiegi"][0]["id"], "gotowe")
    assert "model_options" not in swiat.brama.runs("jarvo")[-1]["cialo"]


def test_opcje_startu_przed_rozmowa(swiat):
    """`GET /opcje?agent=` (wybór modelu na ekranie startu): ta sama lista co stopka rozmowy, przed założeniem rozmowy;
    bieżący = domyślny model agenta, na którym rozmowa i tak by poszła; odczyt tylko z panelu."""
    krotko = swiat.k.get(f"{P}/opcje", params={"agent": "jarvo", "tylko": "model"}).json()["opcje"]
    assert krotko["model"] == "gpt-5.4" and krotko["dostawca"] == "openai-codex"
    o = swiat.k.get(f"{P}/opcje", params={"agent": "jarvo"}).json()["opcje"]
    assert krotko["poziomy"] == o["poziomy"] and "high" in krotko["poziomy"]
    assert o["model"] == "gpt-5.4" and o["zaplecze"] == "hermes"
    assert [m["model"] for m in o["modele"] if m["biezacy"]] == ["gpt-5.4"]
    assert {m["grupa"] for m in o["modele"]} >= {"openai-codex", "anthropic"}
    assert swiat.k.get(f"{P}/opcje").json()["opcje"]["model"] == "gpt-5.4"          # bez agenta: koordynator
    assert swiat.k.get(f"{P}/opcje", headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403


def test_okno_model_openai_codex_gdy_brama_nie_daje_listy(tmp_path):
    """Zadanie A: okno MODEL przy logowaniu ChatGPT (openai-codex, gpt-6-luna) nigdy nie zostaje puste, gdy brama
    nie odpowiada (BladBramy) albo zwróci nieaktualną listę bez zalogowanego dostawcy; pokazuje bieżący gpt-6-luna,
    inne modele openai-codex z rejestru Hermesa i innych podłączonych dostawców."""
    class _BramaPada:
        async def opcje_modeli(self, _agent, odswiez=False):
            raise M.brama.BladBramy("brama niedostępna")

    class _BramaPusta:
        async def opcje_modeli(self, _agent, odswiez=False):
            return {"providers": [], "current_provider": "", "current_model": ""}

    class _BramaStara:
        async def opcje_modeli(self, _agent, odswiez=False):
            return {"providers": [{"slug": "openrouter", "name": "OpenRouter", "authenticated": True,
                                   "models": ["anthropic/claude-sonnet-4"]}],
                    "current_provider": "openrouter", "current_model": "anthropic/claude-sonnet-4"}

    opcje_profilu_dane = {
        "providers": [
            {"slug": "openai-codex", "name": "ChatGPT", "authenticated": True, "is_current": True,
             "models": ["gpt-6-luna", "gpt-5.4", "gpt-5.3-codex"]},
            {"slug": "anthropic", "name": "Anthropic", "authenticated": True,
             "models": ["claude-sonnet-4-5"]},
        ],
        "current_provider": "openai-codex",
        "current_model": "gpt-6-luna",
    }

    class _Sil:
        def __init__(self, brama):
            self.brama = brama

    okno_codex = lambda _p, _w: {"model": "gpt-6-luna", "provider": "openai-codex", "okno": 200_000}

    for brama in (_BramaPada(), _BramaPusta(), _BramaStara()):
        wyk = K.Wykonawca(
            m=M,
            okno=okno_codex,
            opcje_profilu=lambda _a: opcje_profilu_dane,
            rejestr=lambda: [],
        )
        k = K.Kontekst(sil=_Sil(brama), watek=None, agent="jarvo", nazwa="Jarvo", zaplecze="hermes")
        o = asyncio.run(wyk.opcje(k))
        modele = [x["model"] for x in o["modele"]]
        assert "gpt-6-luna" in modele, f"brak gpt-6-luna dla {type(brama).__name__}"
        assert "gpt-5.4" in modele and "claude-sonnet-4-5" in modele
        assert [x["model"] for x in o["modele"] if x["biezacy"]] == ["gpt-6-luna"]
        assert not o.get("niepelne")

    # Nawet bez opcje_profilu (brak Hermesa w PATH): bieżący gpt-6-luna + katalog openai-codex zamiast pustej listy
    def _bez_hermesa(_a):
        raise RuntimeError("brak hermesa")

    wyk_bez = K.Wykonawca(
        m=M,
        okno=okno_codex,
        opcje_profilu=_bez_hermesa,
        rejestr=lambda: [],
    )
    k_bez = K.Kontekst(sil=_Sil(_BramaPada()), watek=None, agent="jarvo", nazwa="Jarvo", zaplecze="hermes")
    o_bez = asyncio.run(wyk_bez.opcje(k_bez))
    modele_bez = [x["model"] for x in o_bez["modele"]]
    assert "gpt-6-luna" in modele_bez and len(modele_bez) >= 2
    assert [x["model"] for x in o_bez["modele"] if x["biezacy"]] == ["gpt-6-luna"]
    assert o_bez["grupy"][0]["slug"] == "openai-codex"


def test_okno_model_wykryty_lokalny_i_powrot_na_chatgpt(swiat):
    """Zadanie B: działający lokalny serwer pojawia się w oknie MODEL w sekcji „Na tym komputerze”; wybór przełącza
    rozmowę na lokalny model i jednym kliknięciem wraca na ChatGPT (openai-codex)."""
    wid, _ = _watek_po_turze(swiat)

    class _AtrapaLokalne:
        def serwery(self):
            return [{"adres": "http://127.0.0.1:8080/v1", "nazwa": "llama-server", "port": 8080,
                     "modele": ["Qwen4-35B-A3B-IQ3_XXS"], "okna": {"Qwen4-35B-A3B-IQ3_XXS": 262144}}]

        def ustawienie(self):
            return {}

    stare = swiat.wyk.lokalne
    swiat.wyk.lokalne = _AtrapaLokalne()
    try:
        o = swiat.k.get(f"{P}/rozmowy/{wid}/opcje").json()["opcje"]
        assert any(g["slug"].startswith("local-ai") and g["rodzaj"] == "lokalny" and "Na tym komputerze" in g["nazwa"]
                   for g in o["grupy"])
        lok = [m for m in o["modele"] if m["provider"] == "local-ai"]
        assert len(lok) == 1 and lok[0]["model"] == "Qwen4-35B-A3B-IQ3_XXS"
        assert lok[0]["podlacz"] == "http://127.0.0.1:8080/v1"
        assert lok[0]["okno"] == 262144

        # przełączenie rozmowy na lokalny model działa od razu (nawet bez restartu bramy)
        w1 = _komenda(swiat, "/model Qwen4-35B-A3B-IQ3_XXS --provider local-ai", wid)["wynik"]
        assert w1["ok"] and "Qwen4-35B-A3B-IQ3_XXS" in w1["wynik"]
        cz = swiat.sil.db.model_czlonka(wid, "jarvo")
        assert cz["model"] == "Qwen4-35B-A3B-IQ3_XXS" and cz["provider"] == "local-ai"

        # powrót jednym kliknięciem na ChatGPT (openai-codex): czyści nadpisanie (wraca do domyślnego gpt-5.4)
        w2 = _komenda(swiat, "/model gpt-5.4 --provider openai-codex", wid)["wynik"]
        assert w2["ok"] and "gpt-5.4" in w2["wynik"]
        cz2 = swiat.sil.db.model_czlonka(wid, "jarvo")
        assert cz2 is None or (cz2["model"] == "gpt-5.4" and cz2["provider"] == "openai-codex")
        assert swiat.k.get(f"{P}/rozmowy/{wid}/licznik").json()["licznik"]["model"] == "gpt-5.4"
    finally:
        swiat.wyk.lokalne = stare


def test_okno_model_cala_lista_dostawcy_i_odswiezenie_katalogu_w_tle():
    """9.12 Hacker: Command Code ma ponad 100 modeli, a okno MODEL pokazywało 8 z krótkiej listy zapasowej bez
    deepseek-v4.1-flash. Okno dostaje całą listę dostawcy, a pierwsze otwarcie prosi bramę w tle o odświeżenie
    katalogów (`odswiez=True`) raz na KATALOG_ODSWIEZ_S na profil."""
    modele_cc = [f"vendor/model-{i}" for i in range(30)] + ["deepseek/deepseek-v4.1-flash"]
    wolania: list[bool] = []

    class _Brama:
        async def opcje_modeli(self, _agent, odswiez=False):
            wolania.append(odswiez)
            return {"providers": [{"slug": "commandcode", "name": "Command Code", "authenticated": True,
                                   "is_current": True, "models": modele_cc}],
                    "current_provider": "commandcode", "current_model": "vendor/model-0"}

    class _Sil:
        brama = _Brama()

    wyk = K.Wykonawca(m=M, okno=lambda _p, _w: {"model": "vendor/model-0", "provider": "commandcode", "okno": 0},
                      opcje_profilu=lambda _a: None, rejestr=lambda: [])
    k = K.Kontekst(sil=_Sil(), watek=None, agent="jarvo-hacker", nazwa="Hacker", zaplecze="hermes")

    async def dwa_otwarcia():
        o = await wyk.opcje(k)
        await wyk.opcje(k)
        await asyncio.sleep(0)
        return o
    o = asyncio.run(dwa_otwarcia())
    assert "deepseek/deepseek-v4.1-flash" in [x["model"] for x in o["modele"]]
    assert wolania.count(True) == 1


def test_wlasny_serwer_nie_jest_abonamentem_ani_zewnetrznym_agentem():
    class Brama:
        async def opcje_modeli(self, _agent, odswiez=False):
            return {"providers": [
                {"slug": "custom", "name": "Studio", "models": ["alfa"], "is_current": True},
                {"slug": "custom:team", "name": "Team", "models": ["beta"]},
                {"slug": "custom:stary", "name": "Old", "models": ["gamma"]},
                {"slug": "custom:narzedzia", "name": "Tools", "models": ["delta"], "auth_type": "external_process"},
            ]}

    wyk = K.Wykonawca(m=M, okno=lambda _p, _w: {"model": "alfa", "provider": "custom", "okno": 0},
                      opcje_profilu=lambda _a: None, rejestr=lambda: [],
                      sprawdz_dostawce=lambda _, slug, w: {"dziala": slug != "custom:stary"})
    k = K.Kontekst(sil=SimpleNamespace(brama=Brama()), watek=None, agent="jarvo", nazwa="Jarvo", zaplecze="hermes")
    opcje = asyncio.run(wyk.opcje(k))
    grupy = {g["slug"]: g for g in opcje["grupy"]}
    for slug in ("custom", "custom:team", "custom:stary"):
        assert grupy[slug]["rodzaj"] == "wlasny" and not grupy[slug].get("zewnetrzny")
    assert grupy["custom:stary"]["zalogowany"] is False
    assert grupy["custom:narzedzia"]["rodzaj"] == "zewnetrzny"
    assert [m["grupa"] for m in opcje["modele"] if m["biezacy"]] == ["custom"]


def test_okno_model_niezalogowany_dostawca_wyszarzony_i_zewnetrzny_acp():
    """8.12 A i C: dostawca bez ważnego tokenu OAuth (nawet gdy Hermes zwrócił authenticated=True ze starego wpisu
    albo jest bieżący w config.yaml) NIE pojawia się jako klikalny model, tylko stoi wyszarzony z `zalogowany: False`
    i `powod: zaloguj`; wyłączony serwer lokalny stoi jako `powod: serwer`; dostawcy ACP mają `zewnetrzny: True`,
    a `/model` na wylogowanego dostawcę odmawia jednym zdaniem."""
    class _Brama:
        async def opcje_modeli(self, _agent, odswiez=False):
            return {"providers": [
                {"slug": "openai-codex", "name": "ChatGPT", "authenticated": True, "is_current": True,
                 "models": ["gpt-5.4", "gpt-5.4-mini"]},
                {"slug": "commandcode", "name": "Command Code", "authenticated": True,
                 "models": ["claude-opus-5", "deepseek/deepseek-v4.1-flash"]},
                {"slug": "agy-acp", "name": "Antigravity (agy)", "authenticated": True,
                 "auth_type": "external_process", "models": ["agy-acp", "gemini-4-neon"]},
                {"slug": "openrouter", "name": "OpenRouter", "authenticated": False, "auth_type": "api_key",
                 "source": "canonical", "models": []},
                {"slug": "local-ai", "name": "Local AI", "authenticated": True, "source": "user-config",
                 "api_url": "http://127.0.0.1:18080/v1", "models": ["qwen3"]},
            ], "model": "gpt-5.4", "provider": "openai-codex"}

    class _LokalneWyl:
        def serwery(self):
            return []

        def ustawienie(self):
            return {"wlaczony": True, "adres": "http://127.0.0.1:18080/v1"}

    def sprawdz(_profil, slug, _wiersz=None):
        s = slug.lower()
        if s == "openai-codex":
            return {"dziala": False, "sposob": "oauth", "zewnetrzny": False}
        if s == "local-ai":
            return {"dziala": False, "sposob": "lokalny", "zewnetrzny": False}
        if s == "agy-acp":
            return {"dziala": True, "sposob": "zewnetrzny", "zewnetrzny": True}
        return {"dziala": True, "sposob": "klucz", "zewnetrzny": False}

    class _Sil:
        brama = _Brama()

    wyk = K.Wykonawca(
        m=M,
        okno=lambda _p, _w: {"model": "gpt-5.4", "provider": "openai-codex", "okno": 200_000},
        opcje_profilu=lambda _a: None,
        rejestr=lambda: [],
        lokalne=_LokalneWyl(),
        sprawdz_dostawce=sprawdz,
    )
    k = K.Kontekst(sil=_Sil(), watek=None, agent="jarvo-hacker", nazwa="Hacker", zaplecze="hermes")
    o = asyncio.run(wyk.opcje(k))
    klikane_dost = {m["provider"] for m in o["modele"]}
    assert "openai-codex" not in klikane_dost and "local-ai" not in klikane_dost and "openrouter" not in klikane_dost
    assert klikane_dost == {"commandcode", "agy-acp"}
    assert o["agent_floty"] is True and o["agent_nazwa"] == "Hacker"
    grupy = {g["slug"]: g for g in o["grupy"]}
    assert grupy["openai-codex"]["zalogowany"] is False and grupy["openai-codex"]["powod"] == "zaloguj"
    assert grupy["openrouter"]["zalogowany"] is False and grupy["openrouter"]["powod"] == "zaloguj"
    assert grupy["local-ai"]["zalogowany"] is False and grupy["local-ai"]["powod"] == "serwer"
    assert grupy["agy-acp"].get("zewnetrzny") is True and grupy["agy-acp"].get("zalogowany", True) is True

    # /model na wylogowanego ChatGPT odmawia jednym zdaniem zamiast przepuszczać
    wyn = asyncio.run(wyk.wykonaj(k, "model", "gpt-5.4 --provider openai-codex")).dane()
    assert not wyn["ok"]
    assert wyn["wynik"] == "ChatGPT nie jest zalogowany: zaloguj się w Ustawienia › Model albo wybierz inny model."
    assert "—" not in wyn["wynik"] and "–" not in wyn["wynik"]


def test_nazwa_modelu_lokalnego_bez_sciezki():
    """11.12 Mac właściciela: model MLX stał w oknie MODEL jako ścieżka katalogu w grupie „?”."""
    assert K.nazwa_lokalna("/Users/jaro/.jarvo/dane/jarvo/models/hf/barozp--Nanbeige4.3-3B-Uncensored-MLX-4bit") \
        == "Nanbeige4.3-3B-Uncensored-MLX-4bit"
    assert K.nazwa_lokalna("C:\\m\\Qwen3-8B-Q4_K_M.gguf") == "Qwen3-8B-Q4_K_M"
    assert K.nazwa_lokalna("qwen3-1-7b") == "qwen3-1-7b"


def test_przeglad_f_nazwa_lokalna_biezacy_i_serwery_lokalne():
    """Przegląd F: nazwa_lokalna nie niszczy nazw z „/” u innych dostawców (Ollama/LM Studio/vLLM) ani `--` w .gguf;
    niezalogowany dostawca z config.yaml nie dostaje `biezacy`, gdy rozmowa stoi na innym modelu; żywy serwer lokalny
    nie znika przy starym GGUF bez wiersza z bramy; działająca ollama ma rodzaj `lokalny`."""
    assert K.nazwa_lokalna("qwen/qwen3-4b") == "qwen/qwen3-4b"
    assert K.nazwa_lokalna("hf.co/bartowski/Qwen3-8B-GGUF:Q4_K_M") == "hf.co/bartowski/Qwen3-8B-GGUF:Q4_K_M"
    assert K.nazwa_lokalna("org/my--model") == "org/my--model"
    assert K.nazwa_lokalna("/models/qwen--4b.gguf") == "qwen--4b"
    assert K.nazwa_lokalna("/tmp/foo--") == "foo--"

    class _Brama:
        async def opcje_modeli(self, _agent, odswiez=False):
            return {"providers": [
                {"slug": "openai-codex", "name": "ChatGPT", "authenticated": False, "is_current": True,
                 "source": "canonical", "models": []},
                {"slug": "ollama", "name": "Ollama", "authenticated": True,
                 "api_url": "http://127.0.0.1:11434/v1", "models": ["qwen/qwen3-4b"]},
            ], "model": "gpt-5.4", "provider": "openai-codex"}

    class _Lokalne:
        def serwery(self):
            return [{"nazwa": "MLX", "port": 8080, "adres": "http://127.0.0.1:8080/v1",
                     "modele": ["/Users/jaro/.jarvo/dane/jarvo/models/hf/barozp--Nanbeige-MLX-4bit"],
                     "okna": {}}]

        def ustawienie(self):
            return {"wlaczony": True, "adres": "http://127.0.0.1:8080/v1"}

    class _Sil:
        brama = _Brama()

    wyk = K.Wykonawca(
        m=M,
        okno=lambda _p, _w: {"model": "stary-model.gguf", "provider": "custom:local-ai", "okno": 32768},
        opcje_profilu=lambda _a: None,
        rejestr=lambda: [],
        lokalne=_Lokalne(),
        sprawdz_dostawce=lambda _p, s, _w=None: (
            {"dziala": False, "sposob": "oauth", "zewnetrzny": False} if s == "openai-codex"
            else {"dziala": True, "sposob": "lokalny", "zewnetrzny": False}
        ),
    )
    k = K.Kontekst(sil=_Sil(), watek=None, agent="jarvo", nazwa="Jarvo", zaplecze="hermes")
    o = asyncio.run(wyk.opcje(k))
    grupy = {g["slug"]: g for g in o["grupy"]}
    # rozmowa stoi na local-ai, więc wylogowany ChatGPT (is_current z config.yaml) NIE może mieć biezacy=True
    assert not grupy["openai-codex"].get("biezacy")
    # działająca ollama ma rodzaj `lokalny`, a nazwa modelu zachowuje „/”
    assert grupy["ollama"]["rodzaj"] == "lokalny"
    assert any(x["nazwa"] == "qwen/qwen3-4b" for x in o["modele"] if x["grupa"] == "ollama")
    # żywy serwer MLX z _modele_lokalne jest na liście, a martwego stary-model.gguf nie ma
    nazwy_lok = [x["nazwa"] for x in o["modele"] if x["provider"] == "local-ai"]
    assert nazwy_lok == ["Nanbeige-MLX-4bit"]
    assert all(x["model"] != "stary-model.gguf" for x in o["modele"])


def test_model_dodany_do_podpietego_serwera_widac_od_razu():
    """12.12: Kernel dopisał qwen4-sc117 do serwera local-ai (llama-swap przez tunel), a lista Hermesa trzymała stare
    modele z pamięci podręcznej (do 1 h), więc właściciel nie mógł go wybrać. Podpięty serwer pytamy wprost."""
    class _Brama:
        async def opcje_modeli(self, _agent, odswiez=False):
            return {"providers": [
                {"slug": "local-ai", "name": "Local AI", "authenticated": True,
                 "api_url": "http://127.0.0.1:18080/v1", "models": ["qwen3.8-27b", "muse-glimmer-1.5-30b"]},
            ], "model": "qwen3.8-27b", "provider": "local-ai"}

    class _Lokalne:
        def serwery(self):
            return []

        def ustawienie(self):
            return {"wlaczony": True, "adres": "http://127.0.0.1:18080/v1"}

        def sprawdz_podlaczony(self):
            return {"qwen3.8-27b": {"context_length": 131072}, "qwen4-sc117": {"context_length": 450560},
                    "muse-glimmer-1.5-30b": {"context_length": 500000}}

    class _Sil:
        brama = _Brama()

    wyk = K.Wykonawca(m=M, okno=lambda _p, _w: {"model": "qwen3.8-27b", "provider": "local-ai", "okno": 131072},
                      opcje_profilu=lambda _a: None, rejestr=lambda: [], lokalne=_Lokalne(),
                      sprawdz_dostawce=lambda _p, s, _w=None: {"dziala": True, "sposob": "lokalny", "zewnetrzny": False})
    o = asyncio.run(wyk.opcje(K.Kontekst(sil=_Sil(), watek=None, agent="jarvo", nazwa="Jarvo", zaplecze="hermes")))
    lok = [(x["model"], x["okno"]) for x in o["modele"] if x["grupa"] == "local-ai"]
    assert sorted(m for m, _ in lok) == ["muse-glimmer-1.5-30b", "qwen3.8-27b", "qwen4-sc117"]
    # 19.12 Kernel: model niezaładowany też pokazuje okno z serwera
    assert ("qwen4-sc117", 450560) in lok and ("muse-glimmer-1.5-30b", 500000) in lok


def test_dostawcy_odkrywani_omp_z_models_yml(tmp_path):
    """12.12: Qwen4 dodany przez Kernela do llama-swap nie pojawiał się w Operatorze, bo omp trzyma listę dostawcy
    z `discovery` w models.db; panel odświeża tylko takich dostawców (`omp models refresh <dostawca>`)."""
    plik = tmp_path / "models.yml"
    plik.write_text("providers:\n  anthropic-api:\n    baseUrl: https://api.anthropic.com\n    models: []\n"
                    "  local-ai:\n    baseUrl: http://127.0.0.1:18080\n    discovery:\n      type: openai-models-list\n",
                    encoding="utf-8")
    assert K.dostawcy_odkrywani_omp(plik) == ["local-ai"]
    assert K.dostawcy_odkrywani_omp(tmp_path / "brak.yml") == []


def test_odswiezenie_dostawcow_omp_wspolne_dla_katalogow_i_rownoleglych_wywolan(monkeypatch):
    """12.12 audyt: katalog panelu, katalogi sesji i `/model` odświeżały listę dostawcy z `discovery` osobno, także
    równolegle na tej samej models.db. Równoległe wywołania czekają na jedno odświeżenie, kolejne po ODSWIEZ_OMP_S."""
    import threading
    wolania = []
    start = threading.Event()

    def run(argv, **_k):
        wolania.append(tuple(argv))
        start.wait(1)
        return None
    monkeypatch.setattr(K, "dostawcy_odkrywani_omp", lambda: ["local-ai"])
    monkeypatch.setattr(K.subprocess, "run", run)
    monkeypatch.setattr(K, "_ODSWIEZONE_OMP", {})
    zegar = [1000.0]
    monkeypatch.setattr(K.time, "monotonic", lambda: zegar[0])
    watki = [threading.Thread(target=K.odswiez_dostawcow_omp, args=("omp",)) for _ in range(3)]
    for w in watki:
        w.start()
    start.set()
    for w in watki:
        w.join()
    assert wolania == [("omp", "models", "refresh", "local-ai")]
    zegar[0] += 10
    K.odswiez_dostawcow_omp("omp")
    assert len(wolania) == 1
    K.odswiez_dostawcow_omp("omp", {"NUMES_API_KEY": "x"})   # inne klucze sesji: osobne odświeżenie
    zegar[0] += K.ODSWIEZ_OMP_S
    K.odswiez_dostawcow_omp("omp")
    assert len(wolania) == 3


def test_okno_wybranego_modelu_lokalnego_z_adresem_dostawcy(monkeypatch):
    """12.12: panel pokazywał 131 072 dla qwen4-sc117 (serwer: 450 560), bo pytał Hermesa o okno bez adresu serwera."""
    import sys
    import types
    wolania = []

    def get_model_context_length(model, base_url="", provider="", config_context_length=None, **_k):
        wolania.append(base_url)
        return 450560 if base_url == "http://127.0.0.1:18080/v1" else 131072
    monkeypatch.setitem(sys.modules, "agent.model_metadata", types.SimpleNamespace(
        get_model_context_length=get_model_context_length))
    monkeypatch.setattr(K, "adres_dostawcy", lambda profil, prov: "http://127.0.0.1:18080/v1" if prov == "local-ai" else "")
    monkeypatch.setitem(sys.modules, "hermes_cli.web_routers.models", types.SimpleNamespace(
        get_model_info=lambda profile: {"model": "deepseek/deepseek-v4.1-flash", "provider": "commandcode",
                                        "effective_context_length": 1048576}))
    assert K.okno_modelu("jarvo", {"model": "qwen4-sc117", "provider": "local-ai"})["okno"] == 450560
    assert wolania == ["http://127.0.0.1:18080/v1"]
    # 21.12: wybór „auto” (pusta nazwa modelu) to model profilu z jego oknem, nie domyślne 256 000 Hermesa
    assert K.okno_modelu("jarvo", {"model": "", "provider": "commandcode"})["okno"] == 1048576
    assert wolania == ["http://127.0.0.1:18080/v1"]


def test_katalog_omp_odswiezany_po_zmianie_models_yml_albo_co_godzine(tmp_path, monkeypatch):
    """`omp models --json` w spoczynku najwyżej raz na godzinę (KATALOG_OMP_S = 3600 s), a po zmianie
    konfiguracji modeli (`models.yml`) odświeża się od razu przy kolejnym pytaniu."""
    import time as _time
    agent_dir = tmp_path / "omp-agent"
    agent_dir.mkdir()
    models_yml = agent_dir / "models.yml"
    models_yml.write_text("providers:\n  local-ai:\n    baseUrl: http://127.0.0.1:18080\n", encoding="utf-8")
    monkeypatch.setenv("PI_CODING_AGENT_DIR", str(agent_dir))
    zegar = [1000.0]
    prawdziwy_monotonic = _time.monotonic
    monkeypatch.setattr(K.time, "monotonic", lambda: zegar[0])
    wolania = []

    def lista_omp(env=None):
        wolania.append(zegar[0])
        return [{"model": "anthropic/claude-opus-4", "provider": "anthropic", "nazwa": "Claude Opus", "okno": 200000,
                 "myslenie": ["high"]}]

    wyk = K.Wykonawca(m=M, lista_omp=lista_omp, rejestr=lambda: [])

    def czekaj_na_kat():
        koniec = prawdziwy_monotonic() + 3.0
        while wyk._stan_katalogu(None)["trwa"] and prawdziwy_monotonic() < koniec:
            _time.sleep(0.01)

    wyk.katalog_omp()
    czekaj_na_kat()
    assert len(wolania) == 1
    # 10 rund co 5,5 minuty (55 minut spoczynku bez zmian models.yml): zero ponownych uruchomień
    for _ in range(10):
        zegar[0] += 330.0
        wyk.katalog_omp()
        czekaj_na_kat()
    assert len(wolania) == 1, f"omp models uruchomił się {len(wolania)} razy w 55 min spoczynku"
    # zmiana models.yml odświeża katalog od razu przy następnym pytaniu (inna długość pliku: zegar Windows ma krok
    # ok. 16 ms, więc dwa zapisy w teście mogą dostać ten sam czas modyfikacji)
    zegar[0] += 1.0
    models_yml.write_text("providers:\n  local-ai:\n    baseUrl: http://127.0.0.1:8081\n", encoding="utf-8")
    wyk.katalog_omp()
    czekaj_na_kat()
    assert len(wolania) == 2
    # bez zmian plików kolejne odświeżenie dopiero po godzinie
    zegar[0] += 3601.0
    wyk.katalog_omp()
    czekaj_na_kat()
    assert len(wolania) == 3
    # okno wyboru modelu: katalog starszy niż 5 min odświeża się przy otwarciu (model dodany na serwerze lokalnym
    # nie zmienia plików konfiguracji), stopka pyta dalej z pamięci
    zegar[0] += 301.0
    wyk.katalog_omp()
    czekaj_na_kat()
    assert len(wolania) == 3
    wyk.katalog_omp(najstarszy_s=K.KATALOG_OMP_WYBOR_S)
    czekaj_na_kat()
    assert len(wolania) == 4
