"""Licznik nieprzeczytanych rozmówcy (uwaga właściciela 18.11: „nagle czerwona kropka z numerkiem 20, a przyszła jedna
wiadomość”): tura z wieloma krokami narzędzi to jedna wiadomość. omp: czytnik_omp.odpowiedzi i rozmowcy._os_omp;
Hermes: czytnik.wiadomosci_po i obserwator._wiadomosci (całość na silniku: tests/test_obserwator.py)."""
from __future__ import annotations

import json
import sqlite3
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from types import SimpleNamespace

import pytest

import atrapa_bramy
from conftest import load_script

cz_omp = load_script("hq/plugin/czytnik_omp.py", "jarvo_test_licznik_czytnik_omp")
czytnik = load_script("hq/plugin/czytnik.py", "jarvo_test_licznik_czytnik")
rozmowcy = load_script("hq/plugin/rozmowcy.py", "jarvo_test_licznik_rozmowcy")
obserwator = load_script("hq/plugin/obserwator.py", "jarvo_test_licznik_obserwator")
scalanie = load_script("hq/plugin/scalanie.py", "jarvo_test_licznik_scalanie")
budzenia = load_script("hq/plugin/budzenia.py", "jarvo_test_licznik_budzenia")

KROKI = 20


@pytest.fixture(autouse=True)
def _czysto():
    cz_omp.zapomnij()


# ----------------------------------------------------------------------------------------------- omp

def msg(i, rodzic, rola, tresc):
    return {"type": "message", "id": i, "parentId": rodzic, "timestamp": f"t{i}", "message": {"role": rola, "content": tresc}}


def dopisz(plik, *wpisy):
    with plik.open("a", encoding="utf-8") as f:
        for w in wpisy:
            f.write(json.dumps(w, ensure_ascii=False) + "\n")


def tura(plik, rodzic, prosba, odp, *, co_krok=lambda: None):
    """Tura omp jak w pliku sesji: prośba, KROKI wywołań narzędzi (każde z wynikiem, część z tekstem przy wywołaniu),
    odpowiedź. `co_krok` woła się po każdym dopisanym wpisie (runda pętli rozmówców w trakcie tury)."""
    n = len(plik.read_text(encoding="utf-8").splitlines()) if plik.exists() else 0
    u = f"u{n}"
    dopisz(plik, msg(u, rodzic, "user", [{"type": "text", "text": prosba}]))
    co_krok()
    r = u
    for k in range(KROKI):
        tresc = [{"type": "toolCall", "id": f"c{n}_{k}", "name": "bash", "intent": f"Krok {k}", "arguments": {}}]
        if k % 5 == 0:                                       # komentarz przy narzędziu (stopReason toolUse)
            tresc.insert(0, {"type": "text", "text": f"Sprawdzam {k}…"})
        dopisz(plik, msg(f"a{n}_{k}", r, "assistant", tresc))
        co_krok()
        dopisz(plik, msg(f"r{n}_{k}", f"a{n}_{k}", "toolResult", [{"type": "text", "text": "wynik"}]))
        co_krok()
        r = f"r{n}_{k}"
    dopisz(plik, msg(f"f{n}", r, "assistant", [{"type": "text", "text": odp}]))
    co_krok()
    return f"f{n}"


def plik_sesji(tmp_path):
    p = tmp_path / "2026_s1.jsonl"
    dopisz(p, {"type": "session", "version": 3, "id": "s1", "timestamp": "t", "cwd": "/tmp"})
    return p


TG = "[Telegram · op · 2026-11-18 · wiadomość 1/1]\nsprawdź dysk"
PANEL = "[Panel · op · 2026-11-18 · #p_abc · wiadomość 1/1]\nsprawdź dysk"


def test_odpowiedzi_omp_tura_z_krokami_to_jedna(tmp_path):
    p = plik_sesji(tmp_path)
    lisc = tura(p, None, TG, "Dysk w porządku.")
    assert cz_omp.odpowiedzi(p) == 1
    lisc = tura(p, lisc, PANEL, "Gotowe.")                 # tura z panelu: liczy ją koniec przebiegu, nie plik
    assert cz_omp.odpowiedzi(p) == 1
    tura(p, lisc, "z terminala", "Zrobione.")
    assert cz_omp.odpowiedzi(p) == 2
    assert cz_omp.odpowiedzi(tmp_path / "brak.jsonl") is None


class Hub:
    def __init__(self, otwarte=()):
        self.zdarzenia, self.otwarte = [], set(otwarte)

    def nadaj(self, typ, dane, watek_id=None):
        self.zdarzenia.append((typ, dane))

    def subskrybowane_watki(self):
        return self.otwarte


@pytest.fixture
def db(tmp_path):
    modul = load_script("hq/plugin/rozmowy.py", "jarvo_test_licznik_baza")
    baza = modul.Rozmowy(tmp_path / "rozmowy.db")
    baza.migruj()
    try:
        yield baza
    finally:
        baza.zamknij()


def test_rownolegla_os_i_licznik_nie_doliczaja_dwa_razy(tmp_path, monkeypatch):
    p = plik_sesji(tmp_path)
    assert cz_omp.odpowiedzi(p) == 0
    dopisz(p, msg("pyt", None, "user", TG), msg("odp", "pyt", "assistant", [{"type": "text", "text": "pierwsza"}]))
    w_srodku, dalej = threading.Event(), threading.Event()
    skrot = cz_omp._skrot

    def zatrzymaj(wpis):
        if wpis["id"] == "odp" and not w_srodku.is_set():
            w_srodku.set()
            assert dalej.wait(5)
        return skrot(wpis)

    monkeypatch.setattr(cz_omp, "_skrot", zatrzymaj)
    with ThreadPoolExecutor(3) as pula:
        licznik = pula.submit(cz_omp.odpowiedzi, str(p))
        try:
            assert w_srodku.wait(5)
            os = pula.submit(cz_omp.os_sesji, p)
            inny = tmp_path / "druga.jsonl"
            dopisz(inny, {"type": "session", "version": 3, "id": "druga"})
            assert pula.submit(cz_omp.odpowiedzi, inny).result(timeout=2) == 0
            # Bez blokady oś kończy odczyt, zanim licznik doliczy ten sam wpis drugi raz.
            from concurrent.futures import wait
            wait([os], timeout=0.25)
        finally:
            dalej.set()
        assert os.result()["wpisy"][-1]["tekst"] == "pierwsza"
        assert licznik.result() == cz_omp.odpowiedzi(p) == 1
    dopisz(p, msg("druga", "odp", "assistant", [{"type": "text", "text": "druga"}]))
    assert cz_omp.odpowiedzi(p) == 2


def test_os_omp_tura_z_dwudziestoma_krokami_daje_jedna_nieprzeczytana(tmp_path, db):
    p = plik_sesji(tmp_path)
    hub = Hub()
    s = rozmowcy.Serwis(db=db, agenci=None, hub=hub, dane=tmp_path,
                        omp=SimpleNamespace(plik_sesji=lambda w: p), czytnik_omp=cz_omp)
    r = {"klucz": "s:op", "watek_id": db.utworz_watek()["id"]}
    s._os_omp(r, None)                                      # pierwszy odczyt: tylko stan
    runda = lambda: s._os_omp(r, None)                      # noqa: E731  runda pętli po każdym wpisie
    lisc = tura(p, None, TG, "Dysk w porządku.", co_krok=runda)
    assert db.watek(r["watek_id"])["nieprzeczytane"] == 1
    assert sum(t == "watek.os" for t, _ in hub.zdarzenia) > KROKI          # oś na żywo dalej po każdym kroku
    assert [d["watek"]["nieprzeczytane"] for t, d in hub.zdarzenia if t == "watek.zmiana"] == [1]
    tura(p, lisc, PANEL, "Gotowe.", co_krok=runda)
    assert db.watek(r["watek_id"])["nieprzeczytane"] == 1                            # z panelu: koniec przebiegu, nie plik


def test_os_omp_nowy_plik_sesji_nie_liczy_calej_historii(tmp_path, db):
    p = plik_sesji(tmp_path)
    tura(p, None, TG, "stara")
    cel = {"p": tmp_path / "brak.jsonl"}
    s = rozmowcy.Serwis(db=db, agenci=None, hub=Hub(), dane=tmp_path,
                        omp=SimpleNamespace(plik_sesji=lambda w: cel["p"]), czytnik_omp=cz_omp)
    r = {"klucz": "s:op", "watek_id": db.utworz_watek()["id"]}
    s._os_omp(r, None)
    cel["p"] = p
    s._os_omp(r, None)
    s._os_omp(r, None)
    assert db.watek(r["watek_id"])["nieprzeczytane"] == 0
    assert [d["watek_id"] for t, d in s.hub.zdarzenia if t == "watek.os"] == [r["watek_id"]]


TELEGRAM = "[Telegram · 25.12 10:05 · wiadomość 1/1]\nco z plikiem?"
AUTOMAT = "[Zwiad · 25.12 10:06 · wiadomość 1/1]\nnowy konkurs"
SYSTEM = "(System: limit konta zużyty w 90%) Zabezpiecz pracę."


@pytest.mark.parametrize("urwana, nastepne, liczy", [
    (PANEL, ["z terminala"], 1), (PANEL, [TELEGRAM], 1), (PANEL, ["z terminala", SYSTEM], 1),
    (PANEL, ["z terminala", AUTOMAT], 1), (PANEL, [SYSTEM, "z terminala"], 1),
    (PANEL, [SYSTEM], 0), (PANEL, [AUTOMAT], 1), (PANEL, ["DOPISEK"], 0),
    (PANEL, [cz_omp.WSTEP_AUTOMATU + "\n\n" + AUTOMAT], 0),
    (PANEL, ["<system-notice>\nInterjection\n</system-notice>\n" + cz_omp.WSTEP_AUTOMATU + "\n\n" + AUTOMAT], 0),
    (PANEL, ["z terminala: cytuję " + cz_omp.WSTEP_DOPISKU], 1),
    ("z terminala", [PANEL], 0), ("z terminala", [PANEL, SYSTEM], 0),
    ("z terminala", ["DOPISEK"], 1), (TELEGRAM, [SYSTEM], 1)])
def test_licznik_po_urwanej_turze_patrzy_na_ostatnia_wiadomosc_wlasciciela(tmp_path, urwana, nastepne, liczy):
    """Tura urwana w środku (omp zginął) nie ma odpowiedzi, a następna wiadomość otwiera nową."""
    from jarvo import sesje_omp
    p = plik_sesji(tmp_path)
    rodzic, n = None, 0
    krok = [{"type": "text", "text": "sprawdzam"}, {"type": "toolCall", "id": "k", "name": "bash", "arguments": {}}]
    dopisek = sesje_omp.WSTEP_DOPISKU + "\n\n" + TELEGRAM
    for x in [urwana, *nastepne]:
        for rola, tresc in (("user", [{"type": "text", "text": dopisek if x == "DOPISEK" else x}]), ("assistant", krok)):
            n += 1
            dopisz(p, msg(f"w{n}", rodzic, rola, tresc))
            rodzic = f"w{n}"
    dopisz(p, msg("koniec", rodzic, "assistant", [{"type": "text", "text": "gotowe"}]))
    assert cz_omp.odpowiedzi(p) == liczy


def test_tura_ktora_omp_zaczal_sam_po_turze_z_panelu(tmp_path):
    """Wynik zadania w tle: omp rusza bez wiadomości, a jego odpowiedzi nie niesie żaden przebieg panelu."""
    p = plik_sesji(tmp_path)
    lisc = tura(p, None, PANEL, "Uruchomiłem budowę.")
    assert cz_omp.odpowiedzi(p) == 0
    dopisz(p, msg("sam", lisc, "assistant", [{"type": "text", "text": "Budowa skończona, 0 błędów."}]))
    assert cz_omp.odpowiedzi(p) == 1


@pytest.mark.parametrize("zrodlo", ["ci-runner", "Strażnik pamięci serwera"])
def test_automat_ma_wlasne_zrodlo_zamiast_terminala(zrodlo):
    tekst = f"[{zrodlo} · op · 25.12 10:06 · wiadomość 1/1]\nReady"
    assert cz_omp.bloki_obwiedni(tekst) == [{"zrodlo": zrodlo.lower(), "tekst": "Ready", "klucz": None}]


@pytest.mark.parametrize("restart", [True, False])
def test_licznik_mimo_awarii_zapisu_i_drugiego_obserwatora(tmp_path, db, restart):
    p, wid = plik_sesji(tmp_path), db.utworz_watek()["id"]
    r = {"klucz": "s:op", "watek_id": wid}

    def serwis():
        return rozmowcy.Serwis(db=db, agenci=None, hub=Hub(), dane=tmp_path,
                               omp=SimpleNamespace(plik_sesji=lambda w: p), czytnik_omp=cz_omp)

    a, b = serwis(), serwis()
    a._os_omp(r, None)
    b._os_omp(r, None)
    lisc = tura(p, None, TG, "Pierwsza.")
    with sqlite3.connect(db.sciezka) as c:
        c.execute("CREATE TRIGGER przerwij BEFORE UPDATE OF nieprzeczytane ON watki "
                  "BEGIN SELECT RAISE(ABORT, 'przerwanie'); END")
        with pytest.raises(sqlite3.IntegrityError, match="przerwanie"):
            a._os_omp(r, None)
        c.execute("DROP TRIGGER przerwij")
    assert db.watek(wid)["nieprzeczytane"] == 0
    if restart:
        a = serwis()
    a._os_omp(r, None)
    assert db.watek(wid)["nieprzeczytane"] == 1
    b._os_omp(r, None)
    assert db.watek(wid)["nieprzeczytane"] == 1
    a.hub.otwarte.add(wid)
    tura(p, lisc, TG, "Widoczna.")
    a._os_omp(r, None)
    b._os_omp(r, None)
    assert db.watek(wid)["nieprzeczytane"] == 1


def test_odpowiedz_przy_wylaczonym_panelu_liczy_sie_po_starcie(tmp_path, db):
    p = plik_sesji(tmp_path)
    r = {"klucz": "s:op", "watek_id": db.utworz_watek()["id"]}

    def serwis():
        return rozmowcy.Serwis(db=db, agenci=None, hub=Hub(), dane=tmp_path,
                               omp=SimpleNamespace(plik_sesji=lambda w: p), czytnik_omp=cz_omp)

    lisc = tura(p, None, TG, "Pierwsza.")
    serwis()._os_omp(r, None)
    assert db.watek(r["watek_id"])["nieprzeczytane"] == 0                            # historia sprzed pierwszego startu
    tura(p, lisc, TG, "Druga, panel nie działał.")
    s = serwis()
    s._os_omp(r, None)
    s._os_omp(r, None)
    assert db.watek(r["watek_id"])["nieprzeczytane"] == 1


# ----------------------------------------------------------------------------------------------- Hermes

def test_wiadomosci_po_hermes_bez_krokow(tmp_path):
    db = atrapa_bramy.baza_profilu(tmp_path / "state.db")
    c = sqlite3.connect(db)
    c.execute("INSERT INTO sessions (id, source, started_at) VALUES ('s', 'telegram', ?)", (time.time(),))

    def w(rola, tresc, **pola):
        dane = {"session_id": "s", "role": rola, "content": tresc, "timestamp": time.time(), **pola}
        return c.execute(f"INSERT INTO messages ({', '.join(dane)}) VALUES ({', '.join('?' * len(dane))})",
                         tuple(dane.values())).lastrowid

    przed = w("assistant", "stara odpowiedź", display_order=1)
    w("user", "z telefonu: sprawdź build", display_order=2)
    for k in range(KROKI):
        tc = json.dumps([{"id": f"c{k}", "type": "function", "function": {"name": "terminal", "arguments": "{}"}}])
        w("assistant", "Sprawdzam…" if k % 5 == 0 else "", tool_calls=tc, display_order=3 + 2 * k)
        w("tool", "wynik", tool_call_id=f"c{k}", display_order=4 + 2 * k)
    w("assistant", "Automatyczna kontynuacja", display_kind="auto_continue")
    w("assistant", "stara odpowiedź (podmiana)", display_order=1)          # ta sama pozycja co przed `po_id`
    w("assistant", "Build zielony.", display_order=100)
    c.commit()
    c.close()
    assert czytnik.wiadomosci_po(db, ["s"], przed) == [("user", "z telefonu: sprawdź build"),
                                                        ("assistant", "Build zielony.")]


def test_obserwator_liczy_odpowiedz_i_rutyne_nie_cisze_ani_wlasciciela():
    o = obserwator.Obserwator(db=None, czytnik=None, rejestr=None, hub=None, agenci=None, home="/tmp", jarvo_dir="/tmp",
                              budzenia=budzenia, scalanie=scalanie)
    assert o._wiadomosci([("user", "z telefonu"), ("assistant", "Build zielony.")]) == 1
    assert o._wiadomosci([("user", "[kanban] Task t_1 completed."), ("assistant", "[SILENT]")]) == 0
    assert o._wiadomosci([("user", "[Cron delivery: Patrol floty]\n✅ gotowe")]) == 1
    assert o._wiadomosci([]) == 0
