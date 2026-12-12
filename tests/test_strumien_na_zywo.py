"""Podgląd pracy modelu Hermesa na żywo w panelu (pkt 1, 2 i 3):
1. delty myślenia (`reasoning.delta`) jako krok „myślę” z przycięciem MYSL_MAKS i utajnianiem;
2. krok pisania argumentów narzędzia (`tool.generating` -> `tool.started` bez dubla -> `tool.completed`);
3. cisza >= 5 s bez zdarzeń: dla modelu lokalnego postęp tokenów i t/s z `/metrics`, dla chmury czas od ostatniego
   zdarzenia (bez odpytywania `/metrics`). Testy z atrapami zdarzeń i zegara, bez prawdziwej bramy."""
from __future__ import annotations

import asyncio
import importlib.util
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


def _rejestr(tmp_path, *, zegar, dostawca="local-ai", metryki=None):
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


def test_mysl_hermesa_od_razu_z_migawka_przycieciem_i_utajnianiem(tmp_path):
    """Pierwszy tekst w otwarciu kroku, dalsze delty po migawce dokładnie raz, także przed zmianą kroku."""
    czas = [100.0]
    przebiegi, db, hub, rej = _rejestr(tmp_path, zegar=lambda: czas[0], dostawca="openai-codex")
    _wid, pid = _utworz_pracujacy(db, rej, czat=True, t=czas[0])

    async def _scenariusz():
        rej._zdarzenie(pid, {"event": "reasoning.delta", "delta": "Analizuję "})
        start = hub.ramki[-1][1]["krok"]
        assert start["trwa"] and start["komentarz"] == "Analizuję "
        rej._zdarzenie(pid, {"event": "reasoning.delta", "delta": "prompt "})
        mig = rej.widok(db.przebieg(pid))
        for frag in ("klucz SEKRET_123 ", "i planuję."):
            rej._zdarzenie(pid, {"event": "reasoning.delta", "delta": frag})
        (krok,) = mig["kroki_dotad"]
        assert krok["komentarz"] == "Analizuję prompt "
        pozniej = "".join(d["tekst"] for t, d in hub.ramki[int(mig["seq"].split(".")[1]):]
                          if t == "przebieg.krokd" and d["kid"] == start["kid"])
        assert krok["komentarz"] + pozniej == "Analizuję prompt klucz [ukryte] i planuję."
        # bardzo długa myśl przycinana do MYSL_MAKS
        rej._zdarzenie(pid, {"event": "reasoning.delta", "delta": "A" * (przebiegi.MYSL_MAKS + 500), "timestamp": czas[0] + 0.2})
        dz = rej.dziennik(pid)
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
