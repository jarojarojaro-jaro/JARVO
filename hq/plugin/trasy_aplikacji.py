"""Trasy startu aplikacji Jarvo (docs/HQ.md „Ekran startu”), na routerze wtyczki pod /api/plugins/jarvo-hq/:

- `GET /app`: start aplikacji jednym zapytaniem: wersja paczki, stan silnika, agenci (jak `GET /agenci`), właściciel
  z USER.md, gotowość (model, brama, profil właściciela; same nazwy i wartości logiczne, aplikacja.py), limity
  wysyłki, funkcje instalacji, liczba pytań zespołu (decyzje z tablicy), stan aktualizacji (jak `GET /update`),
  licznik kanału Aktualizacje `raporty` {nieprzeczytane, przeczytane_do} (raporty.py), aplikacje agentów `aplikacje`
  [{agent, nazwa, nazwa_en, ikona, akcent, strona, strona_wersja?}] (aplikacje_agentow.py)
  i korzeń danych `katalog_danych` (ścieżki floty w tekście: /opt/data albo korzeń instalacji natywnej).
- `GET /podpowiedzi?miejsce=start`: „Czeka na Ciebie” (zgody, pytania zespołu jednym wierszem, nieudana praca) i startery „Na początek”
  (nawyki.db, podpowiedzi.py) w budżecie 4 rzeczy; instalacja z historią pracy (`gotowosc.historia`) bez starterów.
- `POST /podpowiedzi/{id}/reakcja` `{rodzaj, klucz}`: pokazana / kliknieta / odrzucona / nigdy; 204, idempotentne po
  `klucz`; nieznana podpowiedź = 409 `nieznana`. Ochrona zapisu (CSRF) z routera wtyczki (`ochrona.Trasa`).
- `POST /app/poznanie` `{imie, firma, zajecie, linki: [{rodzaj, wartosc}], cele, historia, jezyk, poprawka}`: pierwsze
  spotkanie bez modelu → USER.md i opowieść w skarbcu; odpowiedź `{wlasciciel, gotowosc, profil, historia_wersja}`.
  Brak pola = zapisane zostaje; puste czyści je tylko przy `poprawka`. Treści nie logujemy. Odczyt: spotkanie.py.
- `POST /app/glos` `{tekst, glos, tempo, jezyk}` → `audio/wav` z lokalnego lektora (glos.py); 503 `brak_glosu`, gdy
  w instalacji nie ma `jarvo-tts`, 502 `glos_blad`, gdy lektor nie zrobił pliku.
- `POST /app/glos/przygotuj` `{teksty, glos, tempo, jezyk}` → 202 `{w_kolejce}`: stałe kwestie rozmowy w tle.
- `GET /app/klucz`: dostawcy do karty „Mózg” `{dostawcy: [{id, nazwa, rejestracja}], przedrostki: [[przedrostek, id]]}`
  z rejestru Hermesa (mozg.katalog, tylko dostawcy z modelem dla floty); `GET /app/mozg/narzedzia`: `{narzedzia: [{id,
  nazwa, opis, polecenie}], sprawdzam}`, programy z subskrypcją, których Hermes używa jako modelu (mozg.narzedzia po
  udanej sesji próbnej). Próby idą w tle po kolei dopiero na żądanie (`GET /app/mozg/narzedzia`, z pamięcią na 5 min)
  i po `POST /app/mozg/cli`; trasa oddaje ostatni wynik od ręki, `sprawdzam: true` = pierwszej próby jeszcze nie ma.
- `POST /app/klucz` `{klucz, dostawca?}`: mózg z karty „Mózg” pierwszego spotkania (mozg.py): dostawca wybrany z listy
  albo zgadnięty po przedrostku, sprawdzenie u dostawcy, zapis do głównego `.env`, rozdanie agentom, przełączenie floty
  na zestaw dostawcy; odpowiedź `{dostawca, nazwa, gotowosc}`. Błędy: 422 `nieznany_klucz` / `nieznany_dostawca` /
  `klucz_odrzucony`, 503 `brak_polaczenia`, 409 `brak_zestawu`, 500 `zapis`. Klucz nie wraca w odpowiedzi ani w dzienniku.
- `POST /app/mozg/cli` `{dostawca}`: własne narzędzie z subskrypcją (agy, omp, Copilot CLI: dostawca Hermesa typu CLI
  przez ACP, mozg.podlacz_cli) jako mózg floty; program nie odpowiada albo nie jest zalogowany = 409 `cli_nie_dziala`.
- `POST /app/mozg/chatgpt`: po zalogowaniu ChatGPT w karcie (Hermes: `/api/providers/oauth/openai-codex/start` i
  `/poll`, kod urządzenia) flota przechodzi na `openai-codex`; bez zalogowania 409 `brak_logowania`.
  Obie trasy mózgu po udanym podłączeniu włączają rutyny Jarva, które na mózg czekały (`rutyny.po_mozgu`,
  aplikacja.Rutyny), a `gotowosc.rutyny` w odpowiedzi mówi, czy działają.
- `GET /app/lokalne`: serwery modeli na tym komputerze `{serwery: [{adres, nazwa, port, modele, okna}], dostepne,
  podlaczony}` (lokalne.py: krótkie `GET /v1/models` standardowych portów 127.0.0.1, wynik w pamięci 45 s).
  `POST /app/lokalne` `{adres, klucz?}`: „Model na tym komputerze” i pierwszy wybór wykrytego serwera w oknie MODEL:
  sprawdzenie jednym `GET <adres>/models` i dostawca Local AI w profilach (jarvo/local_ai.wlacz, restart bramy tylko
  bez pracy w toku); odpowiedź `{adres, modele, restart, uwaga, uwaga_en}`. Błędy 422: `zly_adres`,
  `adres_zewnetrzny` (http poza tym komputerem i siecią prywatną), `brak_serwera`, `klucz`, `nie_openai`,
  `brak_modeli`; 503 `brak_instalacji`. Klucz (opcjonalny) idzie do .env jako LOCAL_AI_API_KEY i nie wraca.
- `POST /app/pierwsza-sesja` `{jezyk}`: raz na instalację wątek „Pierwsza sesja” z wpisem systemowym i przebiegiem
  Jarva (skill `pierwsza-sesja`, treść `aplikacja.pierwsza_prosba`, bez wiadomości właściciela); odpowiedź
  `{watek_id, nowa}`. Druga próba zwraca ten sam wątek (`nowa: false`; pusty `watek_id`, gdy wątek usunięto), a po
  odmowie modelu rusza w nim jeszcze raz (pierwsza_sesja.py). Język z żądania trafia do USER.md.
  Bez podłączonego modelu 409 `brak_modelu`, bez imienia w USER.md 409 `brak_profilu`.
- `GET /app/agenci`: agenci właściciela i stan ich wdrożenia (aplikacja.AgenciWlasni, jarvo/agenci.py);
  `POST /app/agenci` `{nazwa, rola, instrukcja}`: nowy agent z własną rozmową (Ustawienia › Zespół › Nowy agent),
  zapis w `<dane>/jarvo/agenci` i prośba o wdrożenie dla pomocnika aktualizacji; 202 `{agent, agenci, wdrozenie}`,
  422 `zle_dane`, 409 `zajete`, 503 `brak_agentow` (testy albo brak instalacji natywnej).
GET tylko z karty panelu (`Sec-Fetch-Site` same-origin/none), błędy w kształcie `{"blad": {kod, komunikat, …}}`.
Testy: tests/test_aplikacja.py.
"""

from __future__ import annotations

import asyncio
import os
import re
import threading
import time
from typing import Any, Awaitable, Callable, Literal

from fastapi import Request
from fastapi.responses import FileResponse, Response
from pydantic import Field

PODPOWIEDZ_WZOR = re.compile(r"^pd_[0-9a-f]{21}$")
NARZEDZIA_S = 300.0                                  # próby programów z subskrypcją w tle co 5 min
UPLOAD_MAX = 52_428_800


def dolacz(router, *, m, trasy, silnik: Callable[[], Any], agenci, gotowosc, nawyki, stan_aktualizacji: Callable[[], dict],
           hello: Callable[[], dict], decyzje: Callable[[], list] | None = None, glos=None,
           mozg: dict | None = None, dostep: Callable[[], dict] | None = None,
           raporty: Callable[[], dict] | None = None, rutyny=None, agenci_wlasni=None,
           aplikacje: Callable[[], list] | None = None, lokalne=None,
           log: Callable[[str], None] | None = None) -> list[str]:
    """Rejestruje trasy startu. `trasy`: moduł trasy_rozmow (BladTrasy, blad, czytaj_cialo, _Model, ODCZYT_ZRODLA).
    `decyzje`: pytania zespołu (hq_core.decisions). Języka nie podajemy: wybiera go
    przełącznik dashboardu w przeglądarce (localStorage), serwer go nie zna. `glos`: lektor aplikacji (glos.Glos);
    None = trasy głosu odpowiadają 503 `brak_glosu`. `mozg`: {home, flota (wywołanie → fleet.json), stan, build_json,
    rozdaj, status} dla tras mózgu; None = 503 `brak_mozgu`. `dostep`: panel w sieci (siec.dostep, Ustawienia ›
    Dostęp, tylko odczyt); None = brak trybu sieci. `raporty`: licznik kanału Aktualizacje (raporty.Archiwum.licznik);
    None = bez licznika. `rutyny`: aplikacja.Rutyny (rutyny Jarva po podłączeniu mózgu); None = trasy mózgu ich nie
    ruszają. `aplikacje`: agenci z aplikacją (aplikacje_agentow.Aplikacje.lista); None = pusta lista. `lokalne`:
    lokalne.Lokalne (model na tym komputerze); None = trasy /app/lokalne odpowiadają 503 `brak_instalacji`."""
    log = log or (lambda _m: None)
    decyzje = decyzje or (lambda: [])
    sciezki: list[str] = []

    def _raporty() -> dict | None:
        if raporty is None:
            return None
        try:
            return raporty()
        except Exception as exc:                     # archiwum zajęte albo uszkodzone nie psuje startu aplikacji
            log(f"jarvo-hq: GET /app raporty: {type(exc).__name__}")
            return None

    def _aplikacje() -> list:
        if aplikacje is None:
            return []
        try:
            return aplikacje()
        except Exception as exc:                     # zły profil agenta nie psuje startu aplikacji
            log(f"jarvo-hq: GET /app aplikacje: {type(exc).__name__}")
            return []

    def _dostep() -> dict | None:
        if dostep is None:
            return None
        try:
            return dostep()
        except Exception as exc:                     # zły plik stanu nie psuje startu aplikacji
            log(f"jarvo-hq: GET /app dostęp: {type(exc).__name__}")
            return None

    class ReakcjaBody(trasy._Model):
        rodzaj: Literal["pokazana", "kliknieta", "odrzucona", "nigdy"]
        klucz: str | None = Field(None, pattern=r"^[A-Za-z0-9_:.-]{1,96}$")

    class LinkBody(trasy._Model):
        rodzaj: Literal["strona", "instagram", "facebook", "tiktok", "youtube", "linkedin", "mapy", "inne"]
        wartosc: str = Field(..., min_length=1, max_length=200)

    class PoznanieBody(trasy._Model):
        imie: str = Field(..., min_length=1, max_length=40)
        firma: str = Field("", max_length=80)
        zajecie: str = Field("", max_length=120)
        linki: list[LinkBody] = Field(default_factory=list, max_length=6)
        cele: list[str] = Field(default_factory=list, max_length=6)
        cele_przed: list[str] | None = Field(None, max_length=6)
        historia: str | None = Field(None, max_length=m.aplikacja.HISTORIA_MAKS)
        historia_wersja: str | None = Field(None, pattern=r"^[0-9a-f]{64}$")
        jezyk: Literal["pl", "en"] | None = None
        poprawka: bool = False

    class GlosBody(trasy._Model):
        tekst: str = Field(..., min_length=1, max_length=400)
        glos: Literal["meski", "damski"] = "meski"
        tempo: Literal["spokojnie", "normalnie", "zwawo"] = "normalnie"
        jezyk: Literal["pl", "en"] = "pl"

    class KluczBody(trasy._Model):
        klucz: str = Field(..., min_length=1, max_length=400)
        dostawca: str = Field("", max_length=64)

    class CliBody(trasy._Model):
        dostawca: str = Field(..., min_length=1, max_length=64)

    class JezykBody(trasy._Model):
        jezyk: Literal["pl", "en"]

    class PierwszaBody(trasy._Model):
        jezyk: Literal["pl", "en"] = "pl"

    class PrzygotujBody(trasy._Model):
        teksty: list[str] = Field(..., min_length=1, max_length=12)
        glos: Literal["meski", "damski"] = "meski"
        tempo: Literal["spokojnie", "normalnie", "zwawo"] = "normalnie"
        jezyk: Literal["pl", "en"] = "pl"

    class AgentBody(trasy._Model):
        nazwa: str = Field(..., min_length=1, max_length=80)
        rola: str = Field(..., min_length=1, max_length=400)
        instrukcja: str = Field("", max_length=120_000)

    class LokalnyBody(trasy._Model):
        adres: str = Field(..., min_length=1, max_length=300)
        klucz: str = Field("", max_length=400)
        domyslny: bool = False

    class LokalnyInstalujBody(trasy._Model):
        domyslny: bool = False
        model: str = Field("", max_length=80)
        hf: str = Field("", max_length=300)
        kwantyzacja: str = Field("", max_length=120)

    def trasa(metoda: str, sciezka: str, **kw):
        sciezki.append(f"{metoda} {sciezka}")
        return router.api_route(sciezka, methods=[metoda], **kw)

    def tylko_ta_strona(request: Request) -> None:
        skad = (request.headers.get("sec-fetch-site") or "").strip().lower()
        if skad and skad not in trasy.ODCZYT_ZRODLA:
            m.ochrona.ODMOWY["razem"] += 1
            log(f"jarvo-hq: odczyt odrzucony GET {request.url.path} (sec-fetch-site={skad[:20]})")
            raise trasy.BladTrasy(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                                  "Read refused: the request did not come from the Jarvo dashboard.")

    def obsluga(fn):
        import functools

        @functools.wraps(fn)
        async def owiniete(*a, **kw):
            try:
                return await fn(*a, **kw)
            except trasy.BladTrasy as e:
                return trasy.blad(e.status, e.kod, e.komunikat, e.komunikat_en, **e.dane)
        return owiniete

    def _sil():
        s = silnik()
        return s if s is not None and s.dziala() else None

    async def _czeka() -> list[dict]:
        s = _sil()
        if s is None or s.db is None:
            return []
        try:
            return await asyncio.to_thread(s.db.czeka_na_wlasciciela, limit=m.podpowiedzi.CZEKA_MAKS)
        except Exception as exc:                       # rozmowy.db zajęta albo stara: ekran startu bez tego bloku
            log(f"jarvo-hq: czeka na Ciebie: {type(exc).__name__}")
            return []

    async def _decyzje() -> list[dict]:
        try:
            return list(await asyncio.to_thread(decyzje) or [])
        except Exception as exc:                       # kanban niedostępny: start bez pytań zespołu
            log(f"jarvo-hq: decyzje: {type(exc).__name__}")
            return []

    @trasa("GET", "/app")
    @obsluga
    async def aplikacja(request: Request):
        tylko_ta_strona(request)
        s = _sil()
        lista, (wlasciciel, got), aktual, pytania = await asyncio.gather(
            asyncio.to_thread(agenci.lista), asyncio.to_thread(gotowosc.calosc), asyncio.to_thread(stan_aktualizacji), _decyzje())
        obrazy_wprost = True
        if s is not None:
            try:
                obrazy_wprost = bool(s._obrazy_wprost())
            except Exception:
                pass
        rozmowcy = []
        if s is not None and getattr(s, "rozmowcy", None) is not None:
            try:                                       # lewa kolumna od pierwszego wyświetlenia (centrum §7)
                rozmowcy = await asyncio.to_thread(s.rozmowcy.lista)
            except Exception as exc:
                log(f"jarvo-hq: GET /app rozmówcy: {type(exc).__name__}")
        return {
            "instalacja": await asyncio.to_thread(gotowosc.instalacja),
            "wersja": hello().get("wersja", ""), "silnik": hello().get("silnik", "awaria"),
            "agenci": lista, "rozmowcy": rozmowcy, "wlasciciel": wlasciciel, "gotowosc": got,
            "ustawienia": {"limit_przebiegow": getattr(s, "limit", None), "upload_max": UPLOAD_MAX,
                           "zalaczniki_max": trasy.ZALACZNIKI_MAKS, "obrazy_max": trasy.OBRAZY_MAKS,
                           "obrazy_body_max": trasy.OBRAZY_BAJTY},
            "funkcje": {"obrazy_wprost": obrazy_wprost, "komputer": os.environ.get("JARVO_KOMPUTER") == "1",
                        "agenci_wlasni": bool(agenci_wlasni is not None and agenci_wlasni.dostepne),
                        "glos": bool(glos is not None and glos.dostepny()),
                        "e2e": os.environ.get("JARVO_E2E") == "1"},
            "decyzje": len(pytania), "aktualizacja": aktual,
            "dostep": _dostep(), "raporty": await asyncio.to_thread(_raporty),
            # korzeń danych z „/”: przeglądarka rozpoznaje po nim ścieżki floty w tekście (hq/web/src/07-sciezki.js)
            "katalog_danych": m.hq_core.sciezki.jako_tekst(m.hq_core.HOME),
            "aplikacje": await asyncio.to_thread(_aplikacje),
        }

    @trasa("GET", "/podpowiedzi")
    @obsluga
    async def podpowiedzi(request: Request, miejsce: str = "start"):
        tylko_ta_strona(request)
        if miejsce != "start":
            raise trasy.BladTrasy(422, "zle_dane", "Nieznane miejsce podpowiedzi.", "Unknown suggestion place.")
        rows, pytania = await asyncio.gather(_czeka(), _decyzje())
        czeka = m.podpowiedzi.czeka_wiersze(rows, 0, pytania)
        floty = await asyncio.to_thread(lambda: [a["name"] for a in agenci.lista()])
        wynik = {"tryb": "start", "podpowiedzi": [], "wersja": ""}
        if not await asyncio.to_thread(gotowosc.historia):  # instalacja z historią pracy: bez starterów „Na początek”
            try:
                wynik = await asyncio.to_thread(nawyki.start, floty, czeka=len(czeka))
            except Exception as exc:                   # nawyki.db zepsuta: same „Czeka”, bez starterów
                log(f"jarvo-hq: podpowiedzi: {type(exc).__name__}")
        return {**wynik, "czeka": czeka}

    @trasa("POST", "/podpowiedzi/{pid}/reakcja", status_code=204)
    @obsluga
    async def reakcja(pid: str, request: Request):
        body = await trasy.czytaj_cialo(request, ReakcjaBody)
        if not PODPOWIEDZ_WZOR.match(pid):
            raise trasy.BladTrasy(409, "nieznana", "Nie ma takiej podpowiedzi.", "No such suggestion.")
        try:
            await asyncio.to_thread(nawyki.reakcja, pid, body.rodzaj, body.klucz)
        except m.podpowiedzi.Nieznana:
            raise trasy.BladTrasy(409, "nieznana", "Nie ma takiej podpowiedzi.", "No such suggestion.") from None
        return Response(status_code=204)

    @trasa("POST", "/app/poznanie")
    @obsluga
    async def poznanie(request: Request):
        # 20 000 znaków opowieści, każdy zapisany w JSON jako para \\uXXXX, i reszta pól
        body = await trasy.czytaj_cialo(request, PoznanieBody, maks=262_144)
        if not m.aplikacja.wiersz_poznania(body.imie, m.aplikacja.IMIE_MAKS):
            raise trasy.BladTrasy(422, "zle_dane", "Podaj imię.", "Enter your name.")
        try:
            wlasciciel, profil = await asyncio.to_thread(gotowosc.zapisz_poznanie, body.model_dump(exclude_unset=True))
        except m.aplikacja.ZmienionaHistoria:
            raise trasy.BladTrasy(409, "zmieniona_historia", "Opowieść zmieniła się w innym oknie. Nie zapisano zmian.",
                                  "Your story changed in another window. Changes were not saved.") from None
        except m.aplikacja.ZmienioneCele:
            raise trasy.BladTrasy(409, "zmienione_cele", "Cele zmieniły się w innym oknie. Nie zapisano zmian.",
                                  "Goals changed in another window. Changes were not saved.") from None
        except OSError as exc:
            log(f"jarvo-hq: poznanie: zapis USER.md ({type(exc).__name__})")
            raise trasy.BladTrasy(500, "zapis", "Nie udało się zapisać profilu.", "Could not save the profile.") from None
        _w, got = await asyncio.to_thread(gotowosc.calosc)
        return {"wlasciciel": wlasciciel, "gotowosc": got, "profil": profil, "historia_wersja": profil["historia_wersja"]}

    @trasa("POST", "/app/poznanie/jezyk")
    @obsluga
    async def jezyk_spotkania(request: Request):
        body = await trasy.czytaj_cialo(request, JezykBody, maks=256)
        try:
            await asyncio.to_thread(gotowosc.zapisz_jezyk, body.jezyk)
        except OSError:
            raise trasy.BladTrasy(500, "zapis", "Nie zapisano języka.", "Could not save your language.") from None
        return {"jezyk": body.jezyk}

    def _lektor():
        if glos is None:
            raise trasy.BladTrasy(503, "brak_glosu",
                                  "Głos Jarva nie jest zainstalowany (doinstaluj: jarvo dodatki lektor).",
                                  "Jarvo's voice is not installed (install: jarvo dodatki lektor).")
        return glos

    @trasa("POST", "/app/glos")
    @obsluga
    async def mowa(request: Request):
        body = await trasy.czytaj_cialo(request, GlosBody)
        lektor = _lektor()
        try:
            sciezka = await lektor.mow(body.tekst, body.glos, body.tempo, body.jezyk)
        except ValueError:
            raise trasy.BladTrasy(422, "zle_dane", "Pusty tekst.", "Empty text.") from None
        except m.glos.BrakGlosu:
            raise trasy.BladTrasy(503, "brak_glosu",
                                  "Głos Jarva nie jest zainstalowany (doinstaluj: jarvo dodatki lektor).",
                                  "Jarvo's voice is not installed (install: jarvo dodatki lektor).") from None
        except (m.glos.BladGlosu, OSError) as exc:
            log(f"jarvo-hq: głos: {type(exc).__name__}")
            raise trasy.BladTrasy(502, "glos_blad", "Lektor nie odpowiedział.", "The voice did not respond.") from None
        return FileResponse(sciezka, media_type="audio/wav", headers={"Cache-Control": "private, max-age=86400"})

    @trasa("POST", "/app/glos/przygotuj", status_code=202)
    @obsluga
    async def przygotuj(request: Request):
        body = await trasy.czytaj_cialo(request, PrzygotujBody)
        lektor = _lektor()
        try:
            n = lektor.przygotuj(body.teksty, body.glos, body.tempo, body.jezyk)
        except m.glos.BrakGlosu:
            raise trasy.BladTrasy(503, "brak_glosu",
                                  "Głos Jarva nie jest zainstalowany (doinstaluj: jarvo dodatki lektor).",
                                  "Jarvo's voice is not installed (install: jarvo dodatki lektor).") from None
        return {"w_kolejce": n}

    # ------------------------------------------------------------------------------------------- mózg
    BLEDY_MOZGU = {
        "nieznany_klucz": (422, "Nie rozpoznaję tego klucza po początku. Wybierz dostawcę z listy i spróbuj jeszcze raz.",
                           "I don't recognise this key by its prefix. Pick the provider from the list and try again."),
        "nieznany_dostawca": (422, "Nie znam takiego dostawcy. Wybierz go z listy.",
                              "Unknown provider. Pick one from the list."),
        "cli_nie_dziala": (409, "{nazwa} nie odpowiada albo nie jest zalogowany. Zaloguj się w nim w terminalu "
                                "i spróbuj jeszcze raz.",
                           "{nazwa} does not answer or is not signed in. Sign in to it in a terminal and try again."),
        "klucz_odrzucony": (422, "{nazwa} nie przyjął tego klucza. Sprawdź, czy wkleiłeś go w całości i czy jest aktywny.",
                            "{nazwa} did not accept this key. Check that you pasted all of it and that it is active."),
        "brak_polaczenia": (503, "Nie mogę teraz sprawdzić klucza u {nazwa}. Sprawdź internet i spróbuj za chwilę.",
                            "I can't check the key with {nazwa} right now. Check the internet and try again."),
        "brak_zestawu": (409, "Ta wersja Jarva nie zna jeszcze tego dostawcy. Zaktualizuj Jarva (jarvo update).",
                         "This Jarvo version doesn't know this provider yet. Update Jarvo (jarvo update)."),
        "zapis": (500, "Nie udało się zapisać klucza. Spróbuj jeszcze raz.", "Could not save the key. Try again."),
    }
    zamek_mozgu = asyncio.Lock()
    prace: set[asyncio.Task] = set()
    start_serwera: asyncio.Task | None = None

    async def _do_konca(zamek: asyncio.Lock, praca: Callable[[], Awaitable[dict]], *, uruchom: bool = False) -> dict:
        """Zmiana mózgu albo serwera lokalnego, jedna naraz. Osobne zadanie z zamkiem w środku: odświeżona strona zrywa
        żądanie, a zaczęta praca idzie do końca i dopiero wtedy wpuszcza następną."""
        nonlocal start_serwera
        # Tylko Start nie ma parametrów. Po odświeżeniu dołącz do jego wyniku,
        # ale nigdy nie łącz dwóch zmian dostawcy ani danych połączenia.
        if uruchom and start_serwera is not None and not start_serwera.done():
            return await asyncio.shield(start_serwera)

        async def pod_zamkiem() -> dict:
            async with zamek:
                return await praca()

        def koniec(z: asyncio.Task) -> None:
            nonlocal start_serwera
            if start_serwera is z:
                start_serwera = None
            prace.discard(z)
            if not z.cancelled():
                z.exception()                         # po zerwanym żądaniu nikt inny błędu nie odbierze

        zadanie = asyncio.create_task(pod_zamkiem())
        if uruchom:
            start_serwera = zadanie
        prace.add(zadanie)
        zadanie.add_done_callback(koniec)
        return await asyncio.shield(zadanie)

    def _mozg() -> dict:
        if mozg is None:
            raise trasy.BladTrasy(503, "brak_mozgu", "Podłączanie mózgu w aplikacji jest niedostępne.",
                                  "Connecting the brain in the app is unavailable.")
        return mozg

    def _blad_mozgu(kod: str, nazwa: str = "") -> trasy.BladTrasy:
        status, pl, en = BLEDY_MOZGU.get(kod, BLEDY_MOZGU["zapis"])
        return trasy.BladTrasy(status, kod, pl.format(nazwa=nazwa or "dostawca"), en.format(nazwa=nazwa or "the provider"))

    def _wywolaj_mozg(fn, **kw):
        k = _mozg()
        return fn(home=k["home"], flota=k["flota"](), stan=k["stan"], build_json=k.get("build_json"), lokalny=lokalne, **kw)

    async def _po_podlaczeniu(wynik: dict) -> dict:
        log(f"jarvo-hq: mózg: {wynik['dostawca']} podłączony ({len(wynik['profile'])} profili)")
        if rutyny is not None:
            await asyncio.to_thread(rutyny.po_mozgu)
        gotowosc.odswiez()
        _w, got = await asyncio.to_thread(gotowosc.calosc)
        return {"dostawca": wynik["dostawca"], "nazwa": wynik["nazwa"], "gotowosc": got}

    # programy z subskrypcją: próby w tle po kolei dopiero na żądanie (GET /app/mozg/narzedzia z pamięcią na
    # NARZEDZIA_S i po POST /app/mozg/cli), bez uruchamiania procesów ACP przy starcie panelu; trasa oddaje ostatni
    # wynik od ręki, `sprawdzam` = pierwszej próby jeszcze nie ma
    narzedzia_zamek = threading.Lock()
    narzedzia_stan: dict = {"lista": [], "gotowe": False, "at": 0.0, "trwa": False, "ponow": False}

    def _sprawdz_narzedzia() -> list[dict]:
        kandydaci = m.mozg.narzedzia()
        wyniki = [m.mozg.sprawdz_cli(n["id"], log=log) for n in kandydaci]
        return [n for n, w in zip(kandydaci, wyniki) if w is not None]

    def _proby_w_tle() -> None:
        while True:
            try:
                lista = _sprawdz_narzedzia()
            except Exception as e:                    # zły rejestr nie blokuje kolejnych prób
                log(f"jarvo-hq: mózg: próby narzędzi: {type(e).__name__}")
                lista = None
            teraz = time.monotonic()
            with narzedzia_zamek:
                if lista is not None:
                    narzedzia_stan["lista"] = lista
                narzedzia_stan["gotowe"] = True
                narzedzia_stan["at"] = teraz
                if narzedzia_stan["ponow"]:
                    narzedzia_stan["ponow"] = False
                    continue
                narzedzia_stan["trwa"] = False
                return

    def _uruchom_proby_narzedzi(*, wymus: bool = False) -> None:
        if mozg is None:
            return
        teraz = time.monotonic()
        with narzedzia_zamek:
            if not wymus and narzedzia_stan["gotowe"] and teraz - narzedzia_stan["at"] < NARZEDZIA_S:
                return
            if narzedzia_stan["trwa"]:
                if wymus:
                    narzedzia_stan["ponow"] = True
                return
            narzedzia_stan["trwa"] = True
            narzedzia_stan["ponow"] = False
        threading.Thread(target=_proby_w_tle, name="jarvo-mozg-narzedzia", daemon=True).start()

    @trasa("GET", "/app/klucz")
    @obsluga
    async def klucz_dostawcy(request: Request):
        """Lista dostawców do wyboru (rejestr Hermesa, tylko ci, dla których flota ma model) i przedrostki do
        zgadywania."""
        tylko_ta_strona(request)
        k = _mozg()
        flota = await asyncio.to_thread(k["flota"])
        kat = await asyncio.to_thread(m.mozg.katalog)
        dostawcy = [{"id": d["id"], "nazwa": d["nazwa"], "rejestracja": d.get("rejestracja") or ""}
                    for d in kat if m.mozg.zestaw_dla(flota, d) is not None]
        # dostawca floty pierwszy na liście (17.12: właściciel szukał Command Code, bo lista i opis go nie pokazywały)
        dostawcy.sort(key=lambda d: d["id"] != (flota.get("modele") or {}).get("domyslny"))
        znane = {d["id"] for d in dostawcy}
        return {"dostawcy": dostawcy, "przedrostki": [[p, i] for p, i in m.mozg.PRZEDROSTKI if i in znane]}

    @trasa("GET", "/app/mozg/narzedzia")
    @obsluga
    async def mozg_narzedzia(request: Request):
        """Programy z subskrypcją, których Hermes naprawdę używa jako modelu (próba w tle na żądanie, odpowiedź od ręki)."""
        tylko_ta_strona(request)
        _mozg()
        _uruchom_proby_narzedzi()
        with narzedzia_zamek:
            return {"narzedzia": list(narzedzia_stan["lista"]), "sprawdzam": not narzedzia_stan["gotowe"]}

    @trasa("POST", "/app/klucz")
    @obsluga
    async def klucz(request: Request):
        body = await trasy.czytaj_cialo(request, KluczBody, maks=2048)
        k = _mozg()
        kat = await asyncio.to_thread(m.mozg.katalog)
        d = m.mozg.znajdz(body.dostawca.strip() or m.mozg.rozpoznaj(body.klucz, kat), kat)
        nazwa = d["nazwa"] if d else ""

        async def praca() -> dict:
            try:
                wynik = await asyncio.to_thread(_wywolaj_mozg, m.mozg.podlacz_klucz, klucz=body.klucz,
                                                dostawca=body.dostawca.strip() or None, kat=kat, rozdaj=k.get("rozdaj"))
            except m.mozg.BladMozgu as e:
                log(f"jarvo-hq: mózg: klucz {d['id'] if d else 'nieznany'}: {e.kod}")
                raise _blad_mozgu(e.kod, nazwa) from None
            return await _po_podlaczeniu(wynik)
        return await _do_konca(zamek_mozgu, praca)

    @trasa("POST", "/app/mozg/cli")
    @obsluga
    async def mozg_cli(request: Request):
        """Własne narzędzie z subskrypcją (dostawca Hermesa typu CLI przez ACP) jako mózg floty."""
        body = await trasy.czytaj_cialo(request, CliBody, maks=256)
        _mozg()
        nazwa = next((n["nazwa"] for n in await asyncio.to_thread(m.mozg.narzedzia) if n["id"] == body.dostawca), "")

        async def praca() -> dict:
            try:
                wynik = await asyncio.to_thread(_wywolaj_mozg, m.mozg.podlacz_cli, pid=body.dostawca,
                                                lista=m.mozg.narzedzia,
                                                sprawdz=lambda pid: m.mozg.sprawdz_cli(pid, log=log))
            except m.mozg.BladMozgu as e:
                log(f"jarvo-hq: mózg: cli {body.dostawca[:40]}: {e.kod}")
                raise _blad_mozgu(e.kod, nazwa) from None
            finally:
                _uruchom_proby_narzedzi(wymus=True)   # stan programu mógł się zmienić: lista na nowo w tle
            return await _po_podlaczeniu(wynik)
        return await _do_konca(zamek_mozgu, praca)

    @trasa("POST", "/app/mozg/chatgpt")
    @obsluga
    async def chatgpt(request: Request):
        await trasy.czytaj_cialo(request, trasy._Model, maks=256)
        k = _mozg()
        stan = await asyncio.to_thread(k["status"], k["home"], m.mozg.CHATGPT)
        if not (stan and stan.get("polaczony")):
            raise trasy.BladTrasy(409, "brak_logowania", "Najpierw zaloguj się kontem ChatGPT.",
                                  "Sign in with your ChatGPT account first.")

        async def praca() -> dict:
            try:
                wynik = await asyncio.to_thread(_wywolaj_mozg, m.mozg.podlacz_chatgpt)
            except m.mozg.BladMozgu as e:
                log(f"jarvo-hq: mózg: chatgpt: {e.kod}")
                raise _blad_mozgu(e.kod, "ChatGPT") from None
            return await _po_podlaczeniu(wynik)
        return await _do_konca(zamek_mozgu, praca)

    # ------------------------------------------------------------------------------------------- model na tym komputerze
    zamek_lokalnego = asyncio.Lock()

    def _lokalne():
        if lokalne is None:
            raise trasy.BladTrasy(503, "brak_instalacji", "Model na tym komputerze jest tu niedostępny.",
                                  "A model on this computer is unavailable here.")
        return lokalne

    @trasa("GET", "/app/lokalne")
    @obsluga
    async def lokalne_stan(request: Request):
        """Serwery modeli wykryte na tym komputerze (krótkie GET /v1/models standardowych portów, wynik w pamięci)."""
        tylko_ta_strona(request)
        return await asyncio.to_thread(_lokalne().stan)

    @trasa("POST", "/app/lokalne")
    @obsluga
    async def lokalne_podlacz(request: Request):
        """„Model na tym komputerze” albo pierwszy wybór wykrytego serwera w oknie MODEL: jedno GET <adres>/models
        i dostawca Local AI w profilach (jarvo/local_ai.wlacz, restart bramy tylko bez pracy w toku). Klucz nie wraca
        w odpowiedzi ani w dzienniku."""
        body = await trasy.czytaj_cialo(request, LokalnyBody, maks=2048)
        lok = _lokalne()

        async def praca() -> dict:
            try:
                wynik = await asyncio.to_thread(lok.podlacz, body.adres, body.klucz, domyslny=body.domyslny)
            except lok.Blad as e:
                log(f"jarvo-hq: model na tym komputerze: {e.kod}")
                status = 503 if e.kod == "brak_instalacji" else 409 if e.kod == "instalacja_trwa" else 422
                raise trasy.BladTrasy(status, e.kod, e.komunikat, e.komunikat_en) from None
            if body.domyslny:
                if rutyny is not None:
                    await asyncio.to_thread(rutyny.po_mozgu)
                gotowosc.odswiez()
                _w, got = await asyncio.to_thread(gotowosc.calosc)
                wynik = {**wynik, "domyslny": True, "gotowosc": got}
            log(f"jarvo-hq: model na tym komputerze: {len(wynik['modele'])} modeli, brama: {wynik['restart']}")
            return wynik
        return await _do_konca(zamek_lokalnego, praca)

    @trasa("GET", "/app/lokalne/plan")
    @obsluga
    async def lokalne_plan(request: Request):
        """Dobór modelu lokalnego do sprzętu, rozmiar pobrania i bieżący postęp instalacji."""
        tylko_ta_strona(request)
        odswiez = request.query_params.get("odswiez") in ("1", "true", "tak")
        return await asyncio.to_thread(_lokalne().plan, odswiez=odswiez)

    @trasa("GET", "/app/lokalne/hf")
    @obsluga
    async def lokalne_hf(request: Request, link: str = ""):
        """Sprawdza repozytorium albo plik GGUF na Hugging Face jednym zapytaniem do API (tylko odczyt)."""
        tylko_ta_strona(request)
        link = (link or "").strip()
        if not link or len(link) > 300:
            raise trasy.BladTrasy(422, "zly_link_hf",
                                  "Wklej link do modelu na Hugging Face (np. Qwen/Qwen3-8B-GGUF).",
                                  "Paste a Hugging Face model link (e.g. Qwen/Qwen3-8B-GGUF).")
        lok = _lokalne()
        try:
            return await asyncio.to_thread(lok.sprawdz_hf, link)
        except lok.Blad as e:
            raise trasy.BladTrasy(503 if e.kod == "brak_instalacji" else 422, e.kod, e.komunikat,
                                  e.komunikat_en) from None
        except Exception as e:
            kod = getattr(e, "kod", "")
            if kod:
                status = 503 if kod == "hf_blad_polaczenia" else 422
                raise trasy.BladTrasy(status, kod, getattr(e, "komunikat", str(e)),
                                      getattr(e, "komunikat_en", str(e))) from None
            log(f"jarvo-hq: lokalne hf: {type(e).__name__}")
            raise trasy.BladTrasy(503, "hf_blad_polaczenia",
                                  "Nie udało się sprawdzić linku Hugging Face.",
                                  "Could not check the Hugging Face link.") from None

    @trasa("POST", "/app/lokalne/zainstaluj")
    @obsluga
    async def lokalne_zainstaluj(request: Request):
        """Instalacja lokalnego modelu jednym kliknięciem albo z linku Hugging Face w tle."""
        body = await trasy.czytaj_cialo(request, LokalnyInstalujBody, maks=1024)
        lok = _lokalne()

        def _po_domyslnym(wynik: dict) -> None:
            if body.domyslny:
                if rutyny is not None:
                    rutyny.po_mozgu()
                gotowosc.odswiez()
                _w, got = gotowosc.calosc()
                if isinstance(wynik, dict):
                    wynik["gotowosc"] = got

        try:
            stan = await asyncio.to_thread(lok.zacznij_instalacje, domyslny=body.domyslny,
                                           model_id=body.model.strip(), hf=body.hf.strip(),
                                           kwantyzacja=body.kwantyzacja.strip(),
                                           po_sukcesie=_po_domyslnym)
        except lok.Blad as e:
            raise trasy.BladTrasy(503 if e.kod == "brak_instalacji" else 422, e.kod, e.komunikat,
                                  e.komunikat_en) from None
        except Exception as e:
            kod = getattr(e, "kod", "")
            if kod:
                raise trasy.BladTrasy(422, kod, getattr(e, "komunikat", str(e)),
                                      getattr(e, "komunikat_en", str(e))) from None
            raise
        log(f"jarvo-hq: instalacja lokalnego modelu rozpoczęta (domyslny={body.domyslny}, hf={bool(body.hf.strip())})")
        return {"instalacja": stan}

    @trasa("POST", "/app/lokalne/uruchom")
    @obsluga
    async def lokalne_uruchom(request: Request):
        """Uruchamia już zainstalowany lokalny serwer `llama-server` (np. z przycisku w REACTOR OFF)."""
        await trasy.czytaj_cialo(request, trasy._Model, maks=256)
        lok = _lokalne()

        async def praca() -> dict:
            try:
                wynik = await asyncio.to_thread(lok.uruchom)
            except lok.Blad as e:
                raise trasy.BladTrasy(503 if e.kod == "brak_instalacji" else 409 if e.kod == "instalacja_trwa" else 422,
                                      e.kod, e.komunikat, e.komunikat_en) from None
            except Exception as e:
                kod = getattr(e, "kod", "")
                if kod:
                    raise trasy.BladTrasy(422, kod, getattr(e, "komunikat", str(e)),
                                          getattr(e, "komunikat_en", str(e))) from None
                raise
            log(f"jarvo-hq: lokalny serwer uruchomiony ({wynik.get('model', '')})")
            return wynik
        return await _do_konca(zamek_lokalnego, praca, uruchom=True)

    # ------------------------------------------------------------------------------------------- pierwsza sesja
    def _istniejacy(sil, wid: str) -> str:
        w = sil.db.watek(wid)
        return wid if w and not w.get("usuniety_at") else ""

    @trasa("POST", "/app/pierwsza-sesja")
    @obsluga
    async def pierwsza(request: Request):
        body = await trasy.czytaj_cialo(request, PierwszaBody, maks=256)
        sil = _sil()
        if sil is None or sil.db is None or sil.rejestr is None:
            raise trasy.BladTrasy(503, "silnik", "Rozmowy jeszcze startują. Spróbuj za chwilę.",
                                  "Conversations are still starting. Try again in a moment.")
        jest = m.aplikacja.pierwsza_sesja(gotowosc.pierwsza)
        if jest and not await asyncio.to_thread(gotowosc.sesja_odmowiona):
            return {"watek_id": await asyncio.to_thread(_istniejacy, sil, jest["watek_id"]), "nowa": False}
        gotowosc.odswiez()
        model = await asyncio.to_thread(gotowosc.model)
        if not model.get("polaczony"):
            raise trasy.BladTrasy(409, "brak_modelu", "Najpierw podłącz mózg.", "Connect the brain first.")
        if not (await asyncio.to_thread(gotowosc.wlasciciel)).get("imie"):
            raise trasy.BladTrasy(409, "brak_profilu", "Najpierw się poznajmy.", "Let's get to know each other first.")
        jezyk = body.jezyk
        try:
            await asyncio.to_thread(gotowosc.zapisz_jezyk, jezyk)
            prosba = await asyncio.to_thread(gotowosc.pierwsza_prosba, jezyk)
        except OSError as exc:
            log(f"jarvo-hq: pierwsza sesja: zapis języka ({type(exc).__name__})")
            raise trasy.BladTrasy(500, "zapis", "Nie udało się zacząć sesji.", "Could not start the session.") from None

        async def _r():
            db, rej, hub = sil.db, sil.rejestr, sil.hub
            jest = m.aplikacja.pierwsza_sesja(gotowosc.pierwsza)    # dwa żądania naraz: drugie widzi zapis pierwszego
            if jest:
                wid = _istniejacy(sil, jest["watek_id"])
                if not gotowosc.sesja_odmowiona():
                    return {"watek_id": wid, "nowa": False}
                if wid:                                              # model odmówił: jeszcze raz w tym samym wątku
                    p = m.aplikacja._modul("pierwsza_sesja").ostatni(db.przebiegi_watku(wid), jest["wpis_id"])
                    try:
                        q = await rej.ponow(p["id"], pierwsza_prosba=prosba)
                        log(f"jarvo-hq: pierwsza sesja: jeszcze raz, przebieg {q['id']}")
                        return {"watek_id": wid, "nowa": False}
                    except m.przebiegi.Blad as e:                    # nie ma już czego ponowić: sesja od nowa
                        log(f"jarvo-hq: pierwsza sesja: bez ponowienia ({e.kod})")
            tekst = m.aplikacja.PIERWSZA_SYSTEM[jezyk]
            w = db.utworz_watek(tytul=m.aplikacja.PIERWSZA_TYTUL[jezyk], koordynator="jarvo", tytul_zrodlo="wlasciciel")
            wpis = db.dodaj_wpis(w["id"], rodzaj="system", tekst=tekst, dane={"typ": "pierwsza_sesja"})
            m.aplikacja.zapisz_pierwsza_sesja(gotowosc.pierwsza, w["id"], wpis["utworzony_at"], wpis["id"])
            hub.nadaj("watek.wpis", {"watek_id": w["id"], "wpis": wpis}, watek_id=w["id"])
            db.zapewnij_czlonka(w["id"], "jarvo")
            p = rej.zlec(watek_id=w["id"], wpis_id=wpis["id"], agent="jarvo", prosba=prosba,
                         zrodlo="system", lancuch_id=wpis["id"])
            db.aktywnosc(w["id"], at=wpis["utworzony_at"], podglad=tekst)
            hub.nadaj("watek.zmiana", {"watek": m.przebiegi.watek_krotki(db.watek(w["id"]) or w)})
            log(f"jarvo-hq: pierwsza sesja: wątek {w['id']}, przebieg {p['id']}")
            return {"watek_id": w["id"], "nowa": True}

        try:
            return await sil.wykonaj(_r())
        except OSError as exc:
            log(f"jarvo-hq: pierwsza sesja: {type(exc).__name__}")
            raise trasy.BladTrasy(500, "zapis", "Nie udało się zacząć sesji.", "Could not start the session.") from None

    # ------------------------------------------------------------------------------------------- agenci właściciela
    def _wlasni():
        if agenci_wlasni is None or not agenci_wlasni.dostepne:
            raise trasy.BladTrasy(503, "brak_agentow", "Nowego agenta zakłada instalacja Jarva na komputerze.",
                                  "New agents need a Jarvo install on a computer.")
        return agenci_wlasni

    @trasa("GET", "/app/agenci")
    @obsluga
    async def agenci_lista(request: Request):
        tylko_ta_strona(request)
        if agenci_wlasni is None:
            return {"dostepne": False, "agenci": [], "wdrozenie": {}}
        return await asyncio.to_thread(agenci_wlasni.stan)

    @trasa("POST", "/app/agenci", status_code=202)
    @obsluga
    async def agent_nowy(request: Request):
        body = await trasy.czytaj_cialo(request, AgentBody, maks=200_000)
        w = _wlasni()
        try:
            wpis = await asyncio.to_thread(w.nowy, body.nazwa, body.rola, body.instrukcja)
        except ValueError as e:                        # agenci.BladAgenta (pl, en, kod)
            raise trasy.BladTrasy(409 if getattr(e, "kod", "") == "zajete" else 422, getattr(e, "kod", "zle_dane"),
                                  getattr(e, "pl", str(e)), getattr(e, "en", str(e))) from None
        except OSError as exc:
            log(f"jarvo-hq: nowy agent: {type(exc).__name__}")
            raise trasy.BladTrasy(500, "zapis", "Nie udało się zapisać agenta.", "Could not save the agent.") from None
        log(f"jarvo-hq: nowy agent {wpis['name']}: wdrożenie zlecone")
        return {"agent": {k: wpis.get(k, "") for k in ("name", "title", "handle", "rola")},
                **await asyncio.to_thread(w.stan)}

    return sciezki
