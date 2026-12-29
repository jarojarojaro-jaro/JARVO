"""jarvo/sesje_omp.py Rpc: duży strumień zdarzeń omp. 22.12: bufor wyjścia omp (128 MB) przepełnił się, omp skończył się
w środku tury i zginęło 5 wiadomości. Prawdziwy omp: tests/live/omp_duzy_strumien.py."""
from __future__ import annotations

import base64
import json
import queue
import threading
from types import SimpleNamespace

import pytest

import test_sesje_omp as T
from test_sesje_omp import at, czekaj, komendy, om, procesy, so, w  # noqa: F401

pytestmark = T.pytestmark


def linie_tury(w, klucz):  # noqa: F811
    zdarzenia, _ = om.ogon(w, om.przebieg(w, klucz)["tura"])
    return zdarzenia


@pytest.mark.parametrize("stary", [False, True])
def test_duze_wyjscie_narzedzia_nie_gubi_konca_ani_odpowiedzi(w, at, stary):  # noqa: F811
    (at / "tryb").write_text("duzo")
    if stary:                                            # odmowa filtra przychodzi bez `id` i nikogo nie obchodzi
        (at / "stary_omp").write_text("")
    om.wyslij(w, "zbuduj", "k1")
    so.skrzynka(w)
    p = om.przebieg(w, "k1")
    assert (p["stan"], p["odpowiedz"]) == ("gotowe", "Gotowe, zrobione.") and len(procesy(at)) == 1
    z = linie_tury(w, "k1")
    typy = [x["typ"] for x in z if x.get("id") == "d1"]
    assert typy[0] == "narzedzie" and typy[-1] == "narzedzie_koniec" and "wyjscie" in typy
    (koniec,) = [x for x in z if x["typ"] == "narzedzie_koniec" and x["id"] == "d1"]
    assert koniec["tekst"].endswith("KONIEC BUDOWY")
    assert "linia 399" in [x for x in z if x["typ"] == "wyjscie"][-1]["tekst"]          # ostatni stan, nie środek
    assert "".join(x["tekst"] for x in z if x["typ"] == "delta") == "Gotowe, zrobione." and z[-1]["ok"] is True
    # kolejna wiadomość idzie dalej, a filtr jest wysłany przed pierwszą
    om.wyslij(w, "dalej", "k2")
    so.skrzynka(w)
    assert om.przebieg(w, "k2")["stan"] == "gotowe" and om.licznik(w)["kontekst"] == 5000
    typy = [c["type"] for c in komendy(at)]
    assert typy.index("set_event_filter") < typy.index("prompt")


def test_filtr_obejmuje_wszystko_co_czyta_skrzynka(w, at):  # noqa: F811
    """Zdarzenie czytane w kodzie, a nieobecne w filtrze, po cichu przestałoby przychodzić."""
    import inspect
    import re
    kod = inspect.getsource(so.Sesja.obsluz) + inspect.getsource(so.Tura.zdarzenie)
    czytane = set(re.findall(r'typ (?:==|in) \(?"(\w+)"(?:, "(\w+)")?', kod))
    czytane = {x for para in czytane for x in para if x}
    zawsze = {"response", "prompt_result", "session_settled", "extension_ui_request", "koniec_procesu"}
    assert czytane - zawsze == set(so.ZDARZENIA_OMP)


def ramka(ident, tekst, **pola):
    return json.dumps({"type": "tool_execution_update", "toolCallId": ident, "partialResult": tekst, **pola},
                      separators=(",", ":"), ensure_ascii=False).encode()


def czytnik(linie):
    """Rpc bez procesu: `linie` to jego stdout, czytane przez `_czytaj`."""
    r = so.Rpc.__new__(so.Rpc)
    r.proc = SimpleNamespace(stdout=SimpleNamespace(buffer=(x + b"\n" for x in linie)))
    r.zdarzenia, r._wyjscia, r._wyjscia_zamek = queue.Queue(), {}, threading.Lock()
    return r


def odbierz(r):
    out = []
    while (e := r.nastepne(0.01)) is not None:
        out.append((e["type"], e.get("partialResult") or e.get("tekst") or ""))
    return out


def test_czeka_tylko_najnowsze_wyjscie_kazdego_narzedzia():
    kawalek = {"type": "rpc_chunk", "chunkId": "c", "index": 0, "count": 1, "data": base64.b64encode(ramka("b", "koniec b")).decode()}
    r = czytnik([ramka("a", "1"), ramka("b", "1"), ramka("a", "1 2"), ramka("a", "1 2 zażółć"), json.dumps(kawalek).encode(),
                 b"nie json", '{"type":"delta","tekst":"ą'.encode()[:-1] + b'"}',
                 json.dumps({"type": "tool_execution_end", "toolCallId": "a"}).encode()])
    r._czytaj()
    assert odbierz(r) == [("tool_execution_update", "1 2 zażółć"), ("tool_execution_update", "koniec b"),
                          ("delta", "\ufffd"), ("tool_execution_end", ""), ("koniec_procesu", "")]
    assert not r._wyjscia


def test_zajeta_skrzynka_nie_zbiera_strumienia_w_pamieci():
    """200 MB ramek, a skrzynka akurat nic nie czyta: czeka jedna ramka, nie dwieście."""
    r = czytnik(ramka("a", "x" * 1_000_000 + str(i)) for i in range(200))
    r._czytaj()
    assert r.zdarzenia.qsize() == 2 and sum(map(len, r._wyjscia.values())) < 1_100_000
    assert r.nastepne(0.01)["partialResult"].endswith("x199") and r.nastepne(0.01) == {"type": "koniec_procesu"}


def test_wyjscie_w_trakcie_odbioru_nie_ginie():
    """Czytnik dokłada ramki, a skrzynka w tym czasie je zdejmuje: ostatni stan zawsze dochodzi."""
    r = czytnik(ramka("a", str(i)) for i in range(20_000))
    watek = threading.Thread(target=r._czytaj)
    watek.start()
    widziane = []
    while (e := r.nastepne(5))["type"] != "koniec_procesu":
        widziane.append(int(e["partialResult"]))
    watek.join()
    assert widziane[-1] == 19_999 and widziane == sorted(widziane)
