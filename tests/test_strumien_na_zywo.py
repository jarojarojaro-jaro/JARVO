"""Podgląd pracy modelu Hermesa na żywo w panelu (pkt 1, 2 i 3):
1. delty myślenia (`reasoning.delta`) jako krok „myślę” z przycięciem MYSL_MAKS i utajnianiem;
2. krok pisania argumentów narzędzia (`tool.generating` -> `tool.started` bez dubla -> `tool.completed`);
3. cisza >= 5 s bez zdarzeń: dla modelu lokalnego postęp tokenów i t/s z `/metrics`, dla chmury czas od ostatniego
   zdarzenia (bez odpytywania `/metrics`). Testy z atrapami zdarzeń i zegara, bez prawdziwej bramy."""
from __future__ import annotations

import asyncio
import importlib.util
import json
import sys
from pathlib import Path
from types import SimpleNamespace

REPO = Path(__file__).resolve().parents[1]


def _zaladuj(nazwa: str):
    klucz = f"jarvo_hq_test_zywo_{nazwa}"
    if klucz in sys.modules:
        return sys.modules[klucz]
    spec = importlib.util.spec_from_file_location(klucz, REPO / "hq" / "plugin" / f"{nazwa}.py")
    mod = importlib.util.module_from_spec(spec)
    sys.modules[klucz] = mod
    spec.loader.exec_module(mod)
    return mod


class _Hub:
    def __init__(self):
        self.ramki: list[tuple[str, dict]] = []
        self._seq = 0

    def kursor(self):
        return f"e1.{self._seq}"

    def subskrybowane_watki(self):
        return set()

    def nadaj(self, typ: str, dane: dict, **_kw):
        self._seq += 1
        self.ramki.append((typ, dict(dane)))


class _Czytnik:
    def nasz_wiersz(self, *_a, **_kw): return None
    def dzierzawa(self, *_a, **_kw): return None
    def odpowiedz_po(self, *_a, **_kw): return False
    def stan_sesji(self, *_a, **_kw): return {"max_id": 0}


class _Brama:
    async def stan(self, *_a, **_kw): return {"status": "running"}


class _Agenci:
    def nazwy_wyswietlane(self): return {"jarvo": "Jarvo"}
    def moze_koordynowac(self, _a): return False


def _rejestr(tmp_path, *, zegar, dostawca="local-ai", metryki=None, rozmiar=None):
    rozmowy = _zaladuj("rozmowy")
    przebiegi = _zaladuj("przebiegi")
    hq_core = _zaladuj("hq_core")
    db = rozmowy.Rozmowy(tmp_path / "rozmowy.db")
    db.migruj()
    hub = _Hub()
    rej = przebiegi.Rejestr(
        db, _Brama(), hub,
        czytnik=_Czytnik(), agenci=_Agenci(), kontekst=None, scalanie=None,
        cialo=lambda *a, **k: {}, cialo_sha=lambda _c: "sha", blad_bramy=RuntimeError,
        utajnij=lambda t: t.replace("SEKRET_123", "[ukryte]"),
        etykieta=hq_core.tool_label, zegar=zegar,
        dostawca_profilu=lambda _a: dostawca,
        metryki_lokalne=metryki,
        rozmiar_rozmowy=rozmiar,
    )
    return przebiegi, db, hub, rej


def _utworz_pracujacy(db, rej, *, czat=False, model=None, t=100.0):
    w = db.utworz_watek(tytul="Rozmowa", czat=czat)
    p = rej.zlec(watek_id=w["id"], wpis_id=None, agent="jarvo", prosba="zrób raport", lancuch_id="l1", czat=czat)
    payload = dict(p.get("payload") or {})
    if model is not None:
        payload["model"] = model
    p = db.zmien_przebieg(p["id"], payload=payload)
    p = rej._przejdz(p, "wysylanie", sesja_id="jarvo_s1", wyslany_at=t, payload_sha="sha1")
    p = rej._przejdz(p, "przyjety", run_id="run_1", przyjety_at=t)
    p = rej._przejdz(p, "pracuje")
    return w["id"], p["id"]


def test_komentarz_nie_zastepuje_odpowiedzi(tmp_path):
    _, db, _, rej = _rejestr(tmp_path, zegar=lambda: 100.0, dostawca="openai-codex")

    async def scenariusz():
        for wynik, stan in (("Raport gotowy.", "gotowe"), ("", "blad")):
            wid, pid = _utworz_pracujacy(db, rej)
            rej._zdarzenie(pid, {"event": "message.delta", "delta": "Sprawdzam."})
            rej._zdarzenie(pid, {"event": "message.interim", "text": "Sprawdzam.", "already_streamed": True})
            rej._zdarzenie(pid, {"event": "run.completed", "output": wynik})
            assert db.przebieg(pid)["stan"] == stan
            if wynik:
                assert db.watek(wid)["podglad"].endswith(wynik)

    asyncio.run(scenariusz())


def test_mysl_hermesa_od_razu_z_migawka_przycieciem_i_utajnianiem(tmp_path):
    """Krok „myślę” od pierwszej paczki, tekst do ostatniej spacji przed zakładką (12.12 przegląd: klucz rozcięty
    między paczki nie wychodzi jawnie), dalsze delty po migawce dokładnie raz, reszta przy zamknięciu kroku."""
    czas = [100.0]
    przebiegi, db, hub, rej = _rejestr(tmp_path, zegar=lambda: czas[0], dostawca="openai-codex")
    _wid, pid = _utworz_pracujacy(db, rej, czat=True, t=czas[0])

    async def _scenariusz():
        rej._zdarzenie(pid, {"event": "reasoning.delta", "delta": "Analizuję "})
        start = hub.ramki[-1][1]["krok"]
        assert start["trwa"] and start["komentarz"] == ""
        rej._zdarzenie(pid, {"event": "reasoning.delta", "delta": "prompt i sprawdzam plik konfiguracji "})
        mig = rej.widok(db.przebieg(pid))
        for frag in ("klucz SEKR", "ET_123 i planuję kolejne kroki tej pracy."):
            rej._zdarzenie(pid, {"event": "reasoning.delta", "delta": frag})
        (krok,) = mig["kroki_dotad"]
        assert krok["komentarz"] == "Analizuję prompt i "
        pozniej = "".join(d["tekst"] for t, d in hub.ramki[int(mig["seq"].split(".")[1]):]
                          if t == "przebieg.krokd" and d["kid"] == start["kid"])
        dz = rej.dziennik(pid)
        assert krok["komentarz"] + pozniej + dz.mysl_ogon == \
            "Analizuję prompt i sprawdzam plik konfiguracji klucz [ukryte] i planuję kolejne kroki tej pracy."
        assert "SEKR" not in json.dumps(hub.ramki, ensure_ascii=False)
        # bardzo długa myśl przycinana do MYSL_MAKS
        rej._zdarzenie(pid, {"event": "reasoning.delta", "delta": "A" * (przebiegi.MYSL_MAKS + 500), "timestamp": czas[0] + 0.2})
        assert len(dz.mysl["komentarz"]) == przebiegi.MYSL_MAKS
        # pierwszy tekst odpowiedzi zamyka myśl (`zmiana` bez `trwa`)
        rej._zdarzenie(pid, {"event": "message.delta", "delta": "Oto wynik.", "timestamp": czas[0] + 0.4})
        assert dz.mysl is None
        zmiany = [d for t, d in hub.ramki if t == "przebieg.narzedzie" and d["faza"] == "zmiana" and d["krok"].get("mysl")]
        assert len(zmiany) == 1 and "trwa" not in zmiany[0]["krok"]
        assert len(zmiany[0]["krok"]["komentarz"]) == przebiegi.MYSL_MAKS

    asyncio.run(_scenariusz())


def test_strumien_przy_dluzszym_kodzie_ciecie_stop_i_spozniona_delta(tmp_path):
    _, db, hub, rej = _rejestr(tmp_path, zegar=lambda: 100.0)
    _, pid = _utworz_pracujacy(db, rej)
    db.zmien_przebieg(pid, payload={"tekst": "x" * 123000})

    async def scenariusz():
        kod = "a\U0001d11e\n" * 40000
        for i in range(0, len(kod), 257):
            rej._zdarzenie(pid, {"event": "message.delta", "delta": kod[i:i+257]})
        rej._zdarzenie(pid, {"event": "tool.generating", "tool": "write_file"})
        mig = rej.widok(db.przebieg(pid))
        assert mig["tekst_dotad"] == kod and mig["granice"][0][0] == 160000
        rej._zdarzenie(pid, {"event": "message.delta", "delta": "gotowe"})
        rej._przejdz(db.przebieg(pid), "zatrzymane")
        assert rej._zdarzenie(pid, {"event": "message.delta", "delta": "za późno"})
        assert "".join(d["tekst"] for t, d in hub.ramki if t == "przebieg.delta") == kod + "\ngotowe"
        koniec, = [i for i, (typ, d) in enumerate(hub.ramki) if typ == "przebieg.koniec" and d["id"] == pid]
        assert not any(typ.startswith("przebieg.") for typ, _ in hub.ramki[koniec + 1:])

    asyncio.run(scenariusz())


def test_krok_generowania_argumentow_zamieniany_na_miejscu_przez_tool_started(tmp_path):
    """Pkt 2: `tool.generating` pokazuje krok natychmiast (z `generuje: True` i `kid`), `tool.started` zamienia go
    na miejscu (`faza: zmiana`, bez drugiego kroku), a `tool.completed` zamyka ten sam krok."""
    czas = [200.0]
    _przebiegi, db, hub, rej = _rejestr(tmp_path, zegar=lambda: czas[0], dostawca="local-ai")
    _wid, pid = _utworz_pracujacy(db, rej, czat=False, model={"provider": "local-ai", "model": "qwen4-sc117"}, t=czas[0])

    async def _scenariusz():
        rej._zdarzenie(pid, {"event": "reasoning.delta", "delta": "Zapiszę plik.", "timestamp": 200.1})
        rej._zdarzenie(pid, {"event": "tool.generating", "tool": "write_file", "timestamp": 200.2})
        dz = rej.dziennik(pid)
        assert dz.mysl is None                       # myśl zamknięta przy starcie narzędzia
        narz = [k for k in dz.kroki if not k.get("mysl")]
        assert len(narz) == 1 and narz[0]["narzedzie"] == "write_file" and narz[0]["generuje"] is True
        kid = narz[0]["kid"]
        assert narz[0]["verb"] == "pisze" and narz[0]["detail"] == ""

        # po wygenerowaniu argumentów przychodzi tool.started: aktualizacja na miejscu (ten sam kid, bez dubla)
        rej._zdarzenie(pid, {"event": "tool.started", "tool": "write_file", "preview": "raport.md", "timestamp": 215.0})
        narz = [k for k in dz.kroki if not k.get("mysl")]
        assert len(narz) == 1 and narz[0]["kid"] == kid and "generuje" not in narz[0]
        assert narz[0]["detail"] == "raport.md" and narz[0]["ts"] == 200.2

        # koniec wykonania narzędzia
        rej._zdarzenie(pid, {"event": "tool.completed", "tool": "write_file", "duration": 0.4, "error": False, "timestamp": 215.4})
        assert len([k for k in dz.kroki if not k.get("mysl")]) == 1
        assert narz[0]["czas_ms"] == 400 and narz[0]["blad"] is False

        fazy = [(d["faza"], d["krok"].get("kid"), d["krok"].get("generuje"), d["krok"].get("detail"))
                for t, d in hub.ramki if t == "przebieg.narzedzie" and not d["krok"].get("mysl")]
        assert fazy == [
            ("start", kid, True, ""),
            ("zmiana", kid, None, "raport.md"),
            ("koniec", kid, None, "raport.md"),
        ]

    asyncio.run(_scenariusz())


def test_cisza_ponad_5s_odpytuje_metryki_dla_lokalnego_i_milczy_dla_chmury(tmp_path):
    """Pkt 3: po >= 5 s ciszy `kontrola` dla modelu lokalnego czyta `/metrics`, liczy wygenerowane tokeny od startu
    tury i t/s i nadaje `przebieg.postep` (także podczas `tool.generating`, ale nie podczas wykonania narzędzia);
    dla chmury nie woła `/metrics`, a `widok` oddaje `ostatnie_zdarzenie_at` dla licznika czasu w pasku."""
    czas = [1000.0]
    stan_metryk = {"tokeny": 5000.0, "sekundy": 100.0, "tempo": None}
    wywolania: list[str] = []

    def czytaj_metryki(model: str):
        wywolania.append(model)
        return dict(stan_metryk)

    _przebiegi, db, hub, rej = _rejestr(tmp_path, zegar=lambda: czas[0], dostawca="local-ai", metryki=czytaj_metryki)
    _wid, pid = _utworz_pracujacy(db, rej, czat=True, model={"provider": "local-ai", "model": "qwen4-sc117"}, t=czas[0])

    async def _scenariusz():
        # zapis bazy na starcie tury (jak w _przyjety)
        await rej._zapamietaj_baze_metryk(pid, "qwen4-sc117")
        assert wywolania == ["qwen4-sc117"]
        # model zaczął pisać argumenty narzędzia i następuje cisza
        rej._zdarzenie(pid, {"event": "tool.generating", "tool": "write_file", "timestamp": 1000.0})
        # 4 s ciszy: za wcześnie (< 5 s), brak odpytania i brak przebieg.postep
        czas[0] = 1004.0
        await rej.kontrola()
        assert len(wywolania) == 1
        assert not any(t == "przebieg.postep" for t, _ in hub.ramki)

        # 6 s ciszy: serwer wygenerował 1200 tokenów w 5 s -> 240 t/s
        czas[0] = 1006.0
        stan_metryk["tokeny"] = 6200.0
        stan_metryk["sekundy"] = 105.0
        await rej.kontrola()
        postepy = [d for t, d in hub.ramki if t == "przebieg.postep"]
        assert len(postepy) == 1
        assert postepy[-1]["postep"] == {"lokalny": True, "cisza_s": 6, "tokeny": 1200, "tps": 240.0}
        assert rej.widok(db.przebieg(pid))["postep"]["tokeny"] == 1200

        # gdy narzędzie zaczyna faktyczne wykonanie (`tool.started`), postęp się czyści i nie odpytuje /metrics
        rej._zdarzenie(pid, {"event": "tool.started", "tool": "write_file", "preview": "x.txt", "timestamp": 1007.0})
        assert rej.dziennik(pid).postep is None
        assert [d for t, d in hub.ramki if t == "przebieg.postep"][-1]["postep"] is None
        ile_przed = len(wywolania)
        czas[0] = 1020.0
        await rej.kontrola()
        assert len(wywolania) == ile_przed

    asyncio.run(_scenariusz())

    # model chmurowy: nigdy nie woła metryki_lokalne, a widok niesie ostatnie_zdarzenie_at dla paska
    wywolania_chm: list[str] = []
    _p2, db2, hub2, rej2 = _rejestr(tmp_path / "chm", zegar=lambda: czas[0], dostawca="openrouter",
                                    metryki=lambda m: wywolania_chm.append(m) or {"tokeny": 10.0})
    czas[0] = 2000.0
    _w2, pid2 = _utworz_pracujacy(db2, rej2, czat=True, model={"provider": "openrouter", "model": "claude"}, t=2000.0)

    async def _chmura():
        rej2._zdarzenie(pid2, {"event": "message.delta", "delta": "Cześć", "timestamp": 2001.0})
        czas[0] = 2010.0
        await rej2.kontrola()
        assert wywolania_chm == []
        assert not any(t == "przebieg.postep" for t, _ in hub2.ramki)
        assert rej2.widok(db2.przebieg(pid2))["ostatnie_zdarzenie_at"] == 2001.0

    asyncio.run(_chmura())


def test_lokalne_tury_nie_dziedzicza_cudzych_tokenow_ani_tempa_po_narzedziu(tmp_path):
    zegar = [500.0]
    licznik = {"tokeny": 2, "sekundy": 1}
    _, db, hub, rej = _rejestr(tmp_path, zegar=lambda: zegar[0], metryki=lambda _: licznik)
    model = {"provider": "custom:local-ai", "model": "qwen"}
    _, a = _utworz_pracujacy(db, rej, model=model, t=zegar[0])

    async def proba():
        await rej._zapamietaj_baze_metryk(a, "qwen")
        _, b = _utworz_pracujacy(db, rej, model=model, t=zegar[0])
        licznik.update(tokeny=702, sekundy=8)
        zegar[0] += 7
        await rej.kontrola()
        assert not any(d.get("postep", {}).get("tokeny") for typ, d in hub.ramki if typ == "przebieg.postep")
        rej._zdarzenie(b, {"event": "run.prefill", "processed": 512, "total": 2400})
        zegar[0] += 10
        await rej.kontrola()
        assert rej.widok(db.przebieg(b))["postep"]["prefill_n"] == 512
        assert rej.widok(db.przebieg(a))["postep"] == {"lokalny": True, "czyta": True}
        rej._zdarzenie(b, {"event": "tool.generating", "tool": "terminal"})
        rej._zdarzenie(b, {"event": "run.tempo", "tokeny": 72, "tps": 11.5})
        assert rej.widok(db.przebieg(b))["postep"]["tps"] == 11.5
        rej._zdarzenie(b, {"event": "tool.started", "tool": "terminal"})
        rej._zdarzenie(b, {"event": "tool.completed", "tool": "terminal", "duration": .01})
        assert rej.widok(db.przebieg(b))["postep"] is None
        rej._koniec(db.przebieg(b), "gotowe")
        zegar[0] += 8
        await rej.kontrola()
        assert "tokeny" not in rej.widok(db.przebieg(a))["postep"]

    asyncio.run(proba())


def test_terminal_bez_startu_i_przerwany_domyka_kod_bez_powtorki(tmp_path):
    _, db, hub, rej = _rejestr(tmp_path, zegar=lambda: 100.0)
    _, pid = _utworz_pracujacy(db, rej)
    for i in range(2):
        rej._zdarzenie(pid, {"event": "tool.generating", "tool": "terminal"})
        rej._zdarzenie(pid, {"event": "tool.args", "tool": "terminal", "slot": f"{i}.0", "delta": f"echo {i} SEKR"})
        rej._zdarzenie(pid, {"event": "tool.args", "tool": "terminal", "slot": f"{i}.0", "delta": "ET_123"})
        if not i:
            rej._zdarzenie(pid, {"event": "tool.completed", "tool": "terminal", "duration": .1})
            widok = rej.widok(db.przebieg(pid))["kroki_dotad"]
            assert len(widok) == 1 and not widok[0].get("generuje") and widok[0]["czas_ms"] == 100
    rej._koniec(db.przebieg(pid), "przerwane")
    assert [d["kod"] for t, d in hub.ramki if t == "przebieg.krokd"] == ["echo 0 [ukryte]", "echo 1 [ukryte]"]


def test_chmura_przed_pierwszym_slowem_mowi_ze_czyta_rozmowe_i_ile(tmp_path):
    """16.12 JARO: Jarvo 3 min bez śladu w panelu (rozmowa 622 tys. tokenów, pamięć podręczna dostawcy wygasła).
    Cisza >= 5 s przed pierwszym słowem tury chmury: `przebieg.postep` {czyta, kontekst}, rozmiar liczony raz;
    pierwsza delta czyści postęp, a późniejsza cisza w tej turze już nie mówi „czyta”."""
    czas = [3000.0]
    rozmiary: list[tuple] = []

    def rozmiar(agent, rodowod, wybrany):
        rozmiary.append((agent, wybrany))
        return {"kontekst": 622275, "okno": 1_000_000}

    _p, db, hub, rej = _rejestr(tmp_path, zegar=lambda: czas[0], dostawca="commandcode", rozmiar=rozmiar)
    _w, pid = _utworz_pracujacy(db, rej, czat=True, model={"provider": "commandcode", "model": "deepseek"}, t=czas[0])

    def postepy():
        return [d["postep"] for t, d in hub.ramki if t == "przebieg.postep"]

    async def _scenariusz():
        czas[0] = 3004.0
        await rej.kontrola()
        assert postepy() == []
        czas[0] = 3006.0
        await rej.kontrola()
        czas[0] = 3090.0
        await rej.kontrola()
        assert postepy() == [{"czyta": True, "kontekst": 622275}]
        assert len(rozmiary) == 1
        assert rej.widok(db.przebieg(pid))["postep"] == {"czyta": True, "kontekst": 622275}
        rej._zdarzenie(pid, {"event": "message.delta", "delta": "Sprawdzam", "timestamp": 3176.0})
        assert postepy()[-1] is None
        czas[0] = 3190.0
        await rej.kontrola()
        assert postepy()[-1] is None

    asyncio.run(_scenariusz())

    # bez licznika rozmiaru: samo „czyta”
    _p2, db2, hub2, rej2 = _rejestr(tmp_path / "bez", zegar=lambda: czas[0], dostawca="commandcode")
    czas[0] = 4000.0
    _w2, pid2 = _utworz_pracujacy(db2, rej2, czat=True, model={"provider": "commandcode", "model": "deepseek"}, t=czas[0])
    czas[0] = 4010.0
    asyncio.run(rej2.kontrola())
    assert [d["postep"] for t, d in hub2.ramki if t == "przebieg.postep"] == [{"czyta": True}]


def test_merge_host_config_ustawia_stream_reasoning_bez_kasowania_enabled(tmp_path):
    """merge_host_config synchronizuje `plugins.stream_reasoning_deltas`, zachowując włączone wtyczki hosta."""
    sys.path.insert(0, str(REPO / "scripts"))
    import merge_host_config
    flota = tmp_path / "host.yaml"
    cel = tmp_path / "cel.yaml"
    flota.write_text("plugins:\n  stream_reasoning_deltas: true\n  enabled:\n  - jarvo-sesje\n", encoding="utf-8")
    cel.write_text("plugins:\n  enabled:\n  - jarvo-hq\n  - jarvo-wiedza\n", encoding="utf-8")
    assert merge_host_config.main([str(flota), str(cel)]) == 0
    wynik = merge_host_config.load(cel)
    assert wynik["plugins"]["stream_reasoning_deltas"] is True
    assert list(wynik["plugins"]["enabled"]) == ["jarvo-hq", "jarvo-wiedza"]


def test_kod_pisany_w_argumentach_rosnie_w_kroku_i_w_migawce_bez_bazy(tmp_path, monkeypatch):
    """`tool.args` dokłada kod do kroku `tool.generating` swojego slotu (drugi zapis w tej turze do drugiego kroku),
    przez `przebieg.krokd` z polem `kod`, utajnia sekrety, ścieżka daje szczegół kroku; kod zostaje w migawce także
    po `tool.started`, nie ustawia ciszy ani zapisu w bazie, a za długi zostaje końcówką."""
    czas = [300.0]
    przebiegi, db, hub, rej = _rejestr(tmp_path, zegar=lambda: czas[0], dostawca="local-ai")
    _wid, pid = _utworz_pracujacy(db, rej, model={"provider": "local-ai", "model": "qwen4-sc117"}, t=czas[0])

    async def _scenariusz():
        rej._zdarzenie(pid, {"event": "tool.generating", "tool": "write_file", "timestamp": 300.1})
        dz = rej.dziennik(pid)
        kid = dz.kroki[-1]["kid"]
        przed = (dz.ostatnie_at, len(dz.zdarzenia), db.przebieg(pid).get("ostatnie_zdarzenie_at"))
        rej._zdarzenie(pid, {"event": "tool.args", "tool": "write_file", "slot": "1.0", "path": "gra/index.html",
                             "delta": "<html>\n"})
        rej._zdarzenie(pid, {"event": "tool.args", "tool": "write_file", "slot": "1.0", "delta": "klucz SEKRET_123\n"})
        assert (dz.ostatnie_at, len(dz.zdarzenia), db.przebieg(pid).get("ostatnie_zdarzenie_at")) == przed
        kody = [d for t, d in hub.ramki if t == "przebieg.krokd"]
        assert kody == []                                    # krótki kod czeka na koniec linii poza zakładką
        zmiana = [d["krok"] for t, d in hub.ramki if t == "przebieg.narzedzie" and d["faza"] == "zmiana"]
        assert zmiana[-1]["kid"] == kid and zmiana[-1]["detail"] and "index.html" in zmiana[-1]["detail"]
        mig = rej.widok(db.przebieg(pid))
        assert mig["kroki_dotad"][-1]["kod"] == "<html>\nklucz [ukryte]\n"   # migawka z utajnionym ogonem
        assert "kod" not in dz.kroki[-1]                     # kod tylko w pamięci, krok (zapisywany) bez niego
        rej._zdarzenie(pid, {"event": "tool.started", "tool": "write_file", "preview": "gra/index.html"})
        kody = [d for t, d in hub.ramki if t == "przebieg.krokd"]
        assert [(d["kid"], d["kod"]) for d in kody] == [(kid, "<html>\nklucz [ukryte]\n")]   # reszta przy starcie
        assert rej.widok(db.przebieg(pid))["kroki_dotad"][-1]["kod"] == "<html>\nklucz [ukryte]\n"
        # drugi plik w tej samej turze: nowy slot -> nowy krok; slot bez kroku (inne narzędzie) pominięty
        rej._zdarzenie(pid, {"event": "tool.completed", "tool": "write_file", "duration": 0.1})
        rej._zdarzenie(pid, {"event": "tool.generating", "tool": "write_file"})
        kid2 = dz.kroki[-1]["kid"]
        rej._zdarzenie(pid, {"event": "tool.args", "tool": "terminal", "slot": "2.0", "delta": "ls"})
        monkeypatch.setattr(przebiegi, "KOD_NA_ZYWO_MAKS", 10)
        monkeypatch.setattr(przebiegi, "KOD_ZAKLADKA", 0)
        monkeypatch.setattr(przebiegi, "KOD_LINIA_MAKS", 5)
        rej._zdarzenie(pid, {"event": "tool.args", "tool": "write_file", "slot": "3.0", "delta": "0123456789abc"})
        assert [(d["kid"], d["kod"]) for t, d in hub.ramki if t == "przebieg.krokd"][-1] == (kid2, "0123456789abc")
        assert "".join(dz.pisane[kid2]) == "3456789abc" and dz.pisane_dl[kid2] == 10
        assert all(d["kod"] != "ls" for t, d in hub.ramki if t == "przebieg.krokd")

    asyncio.run(_scenariusz())


def test_sekret_na_granicy_paczek_kodu_nie_wychodzi_jawnie(tmp_path):
    """12.12 przegląd: `utajnij` na każdej paczce osobno przepuszczał klucz rozcięty między dwie paczki (32 ms).
    Kod idzie do panelu kawałkami do końca linii poza zakładką, więc sekret jest utajniony w całości."""
    _p, db, hub, rej = _rejestr(tmp_path, zegar=lambda: 800.0)
    _wid, pid = _utworz_pracujacy(db, rej, t=800.0)
    rej._zdarzenie(pid, {"event": "tool.generating", "tool": "write_file"})
    for delta in ("a" * 300 + "\nklucz SEKR", "ET_123\n" + "b" * 300 + "\n", "c" * 300 + "\n"):
        rej._zdarzenie(pid, {"event": "tool.args", "tool": "write_file", "slot": "1.0", "delta": delta})
    kod = "".join(d["kod"] for t, d in hub.ramki if t == "przebieg.krokd")
    assert "klucz [ukryte]\n" in kod and "SEKR" not in kod and kod.endswith("b" * 300 + "\n")
    rej._zdarzenie(pid, {"event": "tool.started", "tool": "write_file", "preview": "x"})
    kod = "".join(d["kod"] for t, d in hub.ramki if t == "przebieg.krokd")
    assert kod == "a" * 300 + "\nklucz [ukryte]\n" + "b" * 300 + "\n" + "c" * 300 + "\n"


def test_tempo_tury_ze_strumienia_zostaje_przy_deltach_a_cisza_nie_pyta_metrics(tmp_path):
    """`run.tempo` (model lokalny) daje postęp `strumien` od razu, delty tekstu go nie kasują, a cisza po nim pokazuje
    tylko czas bez `/metrics` (licznik serwera liczy też inne rozmowy). Model w chmurze: tempo pominięte."""
    czas = [500.0]
    wywolania: list[str] = []
    _p, db, hub, rej = _rejestr(tmp_path, zegar=lambda: czas[0], dostawca="openai-codex",
                                metryki=lambda m: wywolania.append(m) or {"tokeny": 1.0})
    _wid, pid = _utworz_pracujacy(db, rej, model={"provider": "local-ai", "model": "qwen4-sc117"}, t=czas[0])

    async def _scenariusz():
        rej._zdarzenie(pid, {"event": "run.tempo", "tokeny": 120, "tps": 248.34, "timestamp": 500.5})
        rej._zdarzenie(pid, {"event": "message.delta", "delta": "Tekst", "timestamp": 500.6})
        postepy = [d["postep"] for t, d in hub.ramki if t == "przebieg.postep"]
        assert postepy == [{"lokalny": True, "strumien": True, "tokeny": 120, "tps": 248.3}]
        czas[0] = 501.5
        assert rej.widok(db.przebieg(pid))["wiek_tempa"] == 1.5
        czas[0] = 507.0
        await rej.kontrola()
        assert [d["postep"] for t, d in hub.ramki if t == "przebieg.postep"][-1] == {"lokalny": True}
        assert wywolania == []

    asyncio.run(_scenariusz())

    _p2, db2, hub2, rej2 = _rejestr(tmp_path / "chm", zegar=lambda: czas[0], dostawca="openai-codex")
    _w2, pid2 = _utworz_pracujacy(db2, rej2, model={"provider": "openai-codex", "model": "gpt"}, t=czas[0])
    rej2._zdarzenie(pid2, {"event": "run.tempo", "tokeny": 50, "tps": 80.0})
    assert not any(t == "przebieg.postep" for t, _ in hub2.ramki)


def test_petla_powtorzen_daje_krok_z_probka(tmp_path):
    """Strażnik pętli z jarvo-sesje (`run.petla`): widoczny krok „przerwał pętlę powtórzeń modelu” z próbką."""
    _p, db, hub, rej = _rejestr(tmp_path, zegar=lambda: 700.0)
    _wid, pid = _utworz_pracujacy(db, rej, t=700.0)
    rej._zdarzenie(pid, {"event": "reasoning.delta", "delta": "Actually, "})
    rej._zdarzenie(pid, {"event": "run.petla", "gdzie": "mysl", "probka": "Actually, wait. SEKRET_123"})
    krok = rej.dziennik(pid).kroki[-1]
    assert krok["verb"] == "przerwał" and krok["blad"] is True and krok["podglad"].endswith("[ukryte]")
    assert rej.dziennik(pid).mysl is None
