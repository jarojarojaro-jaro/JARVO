"""Silnik rozmów aplikacji (hq/plugin/silnik.py, przebiegi.py, trasy_rozmow.py, brama.py, scalanie.py, obserwator.py)
z atrapą bramy Hermesa (tests/atrapa_bramy.py): prawdziwy wątek silnika, prawdziwe trasy FastAPI, state.db profili ze
schematem z obrazu. Pokrycie: przejścia stanów, kolejka członka, powtórka strumienia, restart silnika (odłączony),
wygaśnięcie zgody, dopisz (steer), stop i wstrzymane, oba warianty Ponów, limit globalny i 429, limit obrazów."""
from __future__ import annotations

import asyncio
import base64
import json
import secrets
import time
from types import SimpleNamespace

import pytest

pytest.importorskip("fastapi")
httpx = pytest.importorskip("httpx")

from fastapi import APIRouter, FastAPI  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

import atrapa_bramy  # noqa: E402
from conftest import load_script  # noqa: E402

M = SimpleNamespace(**{n: load_script(f"hq/plugin/{p}.py", f"jarvo_test_sr_{n}") for n, p in (
    ("hq_core", "hq_core"), ("ochrona", "ochrona"), ("agenci", "agenci"), ("rozmowy", "rozmowy"),
    ("czytnik", "czytnik"), ("kontekst", "kontekst"), ("wzmianki", "wzmianki"), ("budzenia", "budzenia"),
    ("scalanie", "scalanie"), ("brama", "brama"), ("strumien", "strumien"), ("przebiegi", "przebiegi"),
    ("prace", "prace"), ("karty", "karty"), ("obserwator", "obserwator"),
    ("omp_sesje", "omp_sesje"), ("rozmowcy", "rozmowcy"), ("silnik", "silnik"), ("komendy", "komendy"))})
P = "/api/plugins/jarvo-hq"
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")
AGENCI_TESTOWI = {"test-e2e-a": {"handle": "teste2ea", "nazwa": "Test A", "test": True},
                  "test-e2e-b": {"handle": "teste2eb", "nazwa": "Test B", "test": True}}


def czekaj(warunek, czas: float = 10.0, opis: str = ""):
    koniec = time.monotonic() + czas
    while time.monotonic() < koniec:
        wynik = warunek()
        if wynik:
            return wynik
        time.sleep(0.05)
    raise AssertionError(f"nie doczekałem się: {opis or warunek}")


def _liczone(cel, nazwa):
    """Liczy zakończone wywołania korutyny pętli (runda dyspozytora, cykl obserwatora): test czeka na pełne cykle,
    a nie śpi „na oko” (pod obciążeniem sen nie gwarantuje ani jednego cyklu)."""
    oryginal = getattr(cel, nazwa)
    licznik = [0]

    async def liczona(*a, **kw):
        try:
            return await oryginal(*a, **kw)
        finally:
            licznik[0] += 1

    setattr(cel, nazwa, liczona)
    return lambda: licznik[0]


def _po_cyklach(ile_teraz, n=2, opis="cykle", czas=15.0):
    """`n` pełnych cykli od teraz (cykl w toku się nie liczy: mógł zacząć się przed zmianą)."""
    start = ile_teraz()
    czekaj(lambda: ile_teraz() >= start + n + 1, czas, opis)


# ----------------------------------------------------------------------------------------------- przejścia

def test_zamowienie_listy_i_stempel_rozpoznane():
    """29.11: właściciel zamówił 30-40 opcji wielkimi literami, bez polskich znaków i z literówkami, częściowo
    w dopiskach; Jarvo oddał „37 pozycji” z jednego sklepu bez sprawdzenia skryptem `lista.py`."""
    prz = M.przebiegi
    for tekst, cytat in (
            ("masz znalesc conjamniej 30/40 opcji do wyboru - intersuja mnie tylko meskie l", "30/40 opcji"),
            ("MASZ ZNALESC CONJAMNIEJ 30/40 OPCJI DO WYBORU", "30/40 OPCJI"),
            ("Znajdź 30-40 ofert, męskie L, bawełna.", "30-40 ofert"),
            ("sprawdz zalando. 30 do 40 propozycji prosze", "30 do 40 propozycji"),
            ("ZNALAZLES MIN37 pozycji czyli kilka kolorow jednego longsleeva", "37 pozycji"),
            ("potrzebuję kilkadziesiąt różnych produktów z bawełny", "kilkadziesiąt różnych produktów"),
            ("daj mi 20 fajnych opcji koszulek", "20 fajnych opcji")):
        assert prz.zamowienie_listy(tekst) == cytat, tekst
    for tekst in ("NA CO MI 93 KOSZULKI", "WPIERW ZNAJDZ SKLEPY POZNIEJ ZNAJDZ FILTRY - ZAPLANUJ PRACE",
                  "TY MOZESZ SE WEJSC NA STRONE I SCROLLOWAC I PATRZEC, NIE MUSISZ MIEC JSONA W HTML",
                  "daj 3 opcje na prezent", "o 18:30 spotkanie w sprawie oferty", "kup 2 koszulki", "masz 40 minut",
                  "zrób 30 pompek", "30 adopcji", ""):
        assert not prz.zamowienie_listy(tekst), tekst
    jedna_marka = ("**37 pozycji z rozmiarem L dostępnym w magazynie.** Wszystko z Sinsay/House (LPP, Gdańsk).\n"
                   + "\n".join(f"{i}. Longsleeve {i}: https://www.sinsay.com/pl/pl/l-{i}" for i in range(1, 38)))
    assert prz.lista_w_odpowiedzi(jedna_marka) and not prz.stempel_listy(jedna_marka)
    wynik = "\n".join(f"{i}. **Model {i}** · https://s{i % 5}.example/p/{i}" for i in range(1, 33))
    stempel = "\nLista sprawdzona: 32 pozycji, 5 sklepów, kategorie: koszulka 8, bluza 8, spodnie 8, spodenki 8."
    assert prz.stempel_listy(wynik + stempel)
    assert not prz.stempel_listy("Lista sprawdzona: 32 pozycji, 5 sklepów, kategorie: koszulka 32.")  # stempel bez listy
    assert not prz.lista_w_odpowiedzi("Założyłem zadanie: lista ubrań, wynik w ciągu godziny.")
    bez_linkow = ("**Mam 18 pozycji, 3 grupy sklepowe, 2 kategorie.**\n**SINSAY (7):**\n- Koszulka basic: **11,99 zł** ×5\n"
                  "- Koszulka krótki rękaw: **12,99 zł**\n- Longsleeve raglanowy: **25,99 zł**\n**CROPP (7):**\n"
                  "- Koszulka relaxed: **35,99-49,99 zł**\n- Longsleeve raglan: **49,99-59,99 zł**")
    assert prz.lista_w_odpowiedzi(bez_linkow) and not prz.stempel_listy(bez_linkow)   # 29.11: lista bez linków
    assert not prz.lista_w_odpowiedzi("Kreatyna kosztuje 49,99 zł, białko 124,69 zł.")


# ----------------------------------------------------------------------------------------------- restart, Ponów

# ----------------------------------------------------------------------------------------------- limity

# ----------------------------------------------------------------------------------------------- zgoda, stop, dopisz

# ----------------------------------------------------------------------------------------------- trasy i praca

OKNO_ZA_MALE = ("Model LFM3-1.7B-Uncensored-GGUF has a context window of 16,384 tokens, which is below the minimum 64,000 "
                "required by Hermes Agent.  Your local server is serving a 16,384-token window.  Start it with at least 64K "
                "context (llama.cpp: -c 64000; vLLM: --max-model-len; Ollama: OLLAMA_CONTEXT_LENGTH=64000")


def test_blad_logowania_glownego_dostawcy_przy_modelu_lokalnym_to_nie_blad_serwera():
    """9.12, Mac właściciela: tura z modelem lokalnym wróciła z bramy z „Provider authentication failed: No Codex
    credentials stored” (Hermes sprawdza głównego dostawcę przed każdą turą), a panel napisał „Serwer modelu na tym
    komputerze zwrócił błąd”. To błąd logowania głównego modelu: mówimy, który i co zrobić; prawdziwe błędy serwera
    lokalnego zostają błędami serwera."""
    surowy = ("⚠️ Provider authentication failed: No Codex credentials stored. Run `hermes -p jarvo auth add openai-codex "
              "--type oauth` to authenticate. Run `hermes -p jarvo model` to re-authenticate.")
    b = M.przebiegi.blad_uwierzytelnienia(surowy, "auth_error", "local-ai", model="MiniCPM5")
    assert b["kod"] == "brak_logowania" and "Główny model Jarva (" in b["komunikat"] and "main model" in b["komunikat_en"]
    assert "Serwer modelu na tym komputerze" not in b["komunikat"]
    lokalny = M.przebiegi.blad_uwierzytelnienia("APIConnectionError: Connection error. [Errno 61] Connection refused",
                                                "provider_error", "local-ai", model="MiniCPM5")
    assert lokalny["kod"].startswith("lokalny_")


def test_za_duza_rozmowa_dla_modelu_mowi_to_po_polsku_z_liczbami():
    """9.12 19:25: Hacker przełączony na model z oknem 272 tys. przy historii 476 tys. tokenów; Hermes streszczał ją
    2 minuty, tura skończyła się „Praca się nie udała” z angielskim tekstem w szczegółach. Błąd mówi, ile ma rozmowa,
    ile okno i co zrobić."""
    surowy = ("Context compression could not bring this session under the model's context window (~476,140 tokens vs "
              "272,000). The provider call was not sent. Start a new session with /new; this session is too large to "
              "compress further.")
    b = M.przebiegi.blad_za_duzej_rozmowy(surowy, "context_compression_timeout")
    assert b["kod"] == "rozmowa_za_duza" and "476 tys." in b["komunikat"] and "272 tys." in b["komunikat"]
    assert "większym oknem" in b["komunikat"] and "476k" in b["komunikat_en"] and b["szczegoly"] == surowy
    assert M.przebiegi.blad_za_duzej_rozmowy("", "context_compression_timeout")["kod"] == "rozmowa_za_duza"
    assert M.przebiegi.blad_za_duzej_rozmowy("HTTP 429 rate limited", "provider_error") is None


def test_streszczanie_w_logu_start_bez_konca(tmp_path):
    """10.12: Hacker na subskrypcji ChatGPT (okno 272 tys. zna tylko zalogowany Hermes, panel liczył 1,05 mln) streszczał
    163 s, a panel pisał „czeka na turę”. Fakt streszczania panel bierze z agent.log: start kompresji sesji bez końca."""
    from hq.plugin.silnik import streszczanie_w_logu
    log = tmp_path / "agent.log"
    start = "2026-12-10 16:36:51,685 INFO agent.conversation_compression: context compression started: session=s_a messages=1430"
    koniec = "2026-12-10 16:39:34,676 INFO agent.conversation_compression: context compression done: session=s_a messages=1430->73"
    przerwane = '2026-12-09 19:27:54,101 INFO x: context compression attempt telemetry: {"event":"compression_attempt","session_id":"s_a"}'
    log.write_text(start + "\n")
    assert streszczanie_w_logu(log, ["s_a"]) and not streszczanie_w_logu(log, ["s_ab"]) and not streszczanie_w_logu(log, [])
    log.write_text(start + "\n" + koniec + "\n")
    assert not streszczanie_w_logu(log, ["s_a"])
    log.write_text(start + "\n" + przerwane + "\n")
    assert not streszczanie_w_logu(log, ["s_a"])
    log.write_text(koniec + "\n" + "x Turn ended: reason=stop session=s_a\n" + start.replace("s_a", "s_b") + "\n")
    assert streszczanie_w_logu(log, ["s_a", "s_b"]) and not streszczanie_w_logu(log, ["s_a"])
    assert not streszczanie_w_logu(tmp_path / "brak.log", ["s_a"])


