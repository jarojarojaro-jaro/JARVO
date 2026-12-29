"""Listy modeli dostawców omp z `models.yml`, odświeżane same (docs/HQ.md „Klucz API dla sesji omp”): panel w tle pyta
dostawcę o `GET /models`, dopisuje nowe modele i wycofuje te, których dostawca już nie ma, bez ponownego podłączania
klucza. Wybór modelu na to nie czeka: okno pokazuje listę, którą ma, a nowa przychodzi za chwilę.

- **Lista w pliku** (`models:`): nowe modele rozmowy dochodzą na koniec, reszta pliku (kolejność, komentarze, ręczne
  ustawienia) zostaje. Wycofany model staje się komentarzem `# jarvo:retired`; gdy wróci do dostawcy, wracają też jego
  ustawienia. Panel wpisuje tylko to, co dostawca podał: bez okna i myślenia (np. Fortytwo podaje same identyfikatory)
  uzupełnia je omp ze swojego katalogu.
- **Lista z serwera** (`discovery`): `omp models refresh <dostawca>`.
- Awaria, niepełna odpowiedź albo zmiana pliku w trakcie pytania = plik bez zmian. 401, 402, 403 i 412 to odmowa konta
  (`blad_konta` przy dostawcy w oknie wyboru), reszta to zwykły błąd z rosnącym odstępem prób.

Stan `<katalog omp>/.models.jarvo.json` (600, bez kluczy): dostawca → {proba, czas, bledy, blad, wycofane, discovery}.
Klucz bierze z `panel.sekrety` sesji (odmowa jednej = klucz następnej) albo ze środowiska panelu, nigdy z odpowiedzi
ani do dziennika. Testy: tests/test_odswiezanie_omp.py.
"""
from __future__ import annotations

import http.client
import json
import os
import re
import subprocess
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Callable, Iterable

PLIK_YML = "models.yml"
PLIK_STANU = ".models.jarvo.json"
ARCHIWUM = "# jarvo:retired "
SPRAWDZAJ_S = 300.0                 # co tyle wątek tła patrzy, czy komuś minął termin
TLO_S = 6 * 3600.0                  # bez otwierania okna wyboru
WYBOR_S = 3600.0                    # przy otwarciu okna: lista zapisana w pliku
WYBOR_DISCOVERY_S = 300.0           # przy otwarciu okna: lista z serwera (model dodany na serwerze lokalnym)
BLAD_MAKS_S = 24 * 3600.0
BLAD_DISCOVERY_MAKS_S = 3600.0
CZAS_S = 15.0
PROGRAM_S = 30.0
ODPOWIEDZ_MAKS = 4 * 1024 * 1024
ODMOWY = frozenset({"401", "402", "403", "412"})
API = frozenset({"openai-completions", "openai-responses", "anthropic-messages"})
# człony nazw modeli, które nie prowadzą rozmowy; zgodne API często podają samo `id`
NIE_ROZMOWA = frozenset("embed embedding embeddings rerank reranker moderation tts stt whisper speech transcription transcribe "
                        "audio image images dalle flux diffusion video sora music upscale bge".split())
ROZMOWA = frozenset({"chat", "chat-completion", "chat-completions", "conversational", "text-generation", "llm"})


class BladListy(Exception):
    """Powód nieudanego odświeżenia: krótki kod bez treści odpowiedzi i bez klucza."""

    def __init__(self, kod: str):
        super().__init__(kod)
        self.kod = kod


class _BezPrzekierowan(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *_a, **_k):          # klucz nie idzie pod inny adres niż ten z models.yml
        return None


_OTWIERACZ = urllib.request.build_opener(_BezPrzekierowan)


def _yaml():
    try:
        import hermes_yaml as yaml  # noqa: PLC0415  (Hermes 1.0: ruamel; PyYAML-a w jego środowisku nie ma)
    except ImportError:
        import yaml  # noqa: PLC0415
    return yaml


def _wczytaj_yaml(tekst: str) -> Any:
    try:
        return _yaml().safe_load(tekst)
    except Exception:                                # noqa: BLE001 - różne klasy błędów PyYAML i ruamel
        raise BladListy("yaml") from None


def _obslugiwany(wpis: object) -> bool:
    return isinstance(wpis, dict) and bool(wpis.get("discovery") or (
        isinstance(wpis.get("models"), list) and wpis.get("api") in API and wpis.get("auth") != "oauth"))


# ---------------------------------------------------------------------------------------------- odpowiedź dostawcy

def model_rozmowy(m: dict) -> bool:
    """Czy model z listy dostawcy prowadzi rozmowę: najpierw to, co dostawca mówi wprost, na końcu człony nazwy."""
    mozliwosci = m.get("capabilities") if isinstance(m.get("capabilities"), dict) else {}
    for v in (m.get("supports_chat"), mozliwosci.get("chat")):
        if isinstance(v, bool):
            return v
    punkty = m.get("supported_endpoints")
    if isinstance(punkty, list):
        return any(isinstance(p, str) and p.endswith(("/chat/completions", "/responses")) for p in punkty)
    for pole in ("kind", "type", "task", "model_type", "pipeline_tag"):
        rodzaj = m.get(pole).lower() if isinstance(m.get(pole), str) else ""
        if rodzaj in ROZMOWA:
            return True
        if rodzaj not in ("", "model", "language"):
            return False
    budowa = m.get("architecture") if isinstance(m.get("architecture"), dict) else {}
    for wyjscia in (m.get("output_modalities"), budowa.get("output_modalities")):
        if isinstance(wyjscia, list):
            return "text" in wyjscia
    nazwa = m["id"].lower()
    return "dall-e" not in nazwa and NIE_ROZMOWA.isdisjoint(re.split(r"[^a-z0-9]+", nazwa))


def modele_z_odpowiedzi(dane: object, klucz: str = "") -> list[dict]:
    """Cała lista modeli z `GET /models`; błąd, kolejna strona albo wpis bez poprawnego `id` = BladListy, bo skrócona
    lista wycofałaby działające modele."""
    if not isinstance(dane, dict) or not isinstance(dane.get("data"), list):
        raise BladListy("dane")
    if dane.get("error") or dane.get("has_more") or dane.get("next"):
        raise BladListy("niepelna")
    modele: dict[str, dict] = {}
    for m in dane["data"]:
        i = m.get("id") if isinstance(m, dict) else None
        if not isinstance(i, str) or not 0 < len(i) <= 256 or not i.isprintable() or any(c.isspace() for c in i) \
                or (klucz and klucz in i):
            raise BladListy("id")
        modele.setdefault(i, m)
    if not modele:
        raise BladListy("pusta")
    return list(modele.values())


def adres_listy(wpis: dict) -> str:
    url = wpis.get("baseUrl")
    if not isinstance(url, str) or not re.fullmatch(r"https?://[^\s?#]+", url):
        raise BladListy("url")
    url = url.rstrip("/")
    if wpis.get("api") == "anthropic-messages":
        return f"{url.removesuffix('/v1')}/v1/models?limit=1000"
    odkrywanie = wpis.get("discovery")
    if isinstance(odkrywanie, dict) and odkrywanie.get("injectV1") is not False and not url.endswith("/v1"):
        url += "/v1"                                 # tak omp składa adres listy z serwera
    return f"{url}/models"


def _klucz(wpis: dict, env: dict[str, str]) -> str:
    k = wpis.get("apiKey")
    if wpis.get("auth") == "none" or k is None:
        return ""
    if not isinstance(k, str) or not k:
        raise BladListy("klucz")
    if k.startswith("!"):                            # polecenie z models.yml właściciela, jak w `omp models refresh`
        try:
            p = subprocess.run(k[1:], shell=True, capture_output=True, text=True, timeout=5, stdin=subprocess.DEVNULL,
                               env={**os.environ, **env})
        except (OSError, subprocess.SubprocessError, UnicodeDecodeError):
            raise BladListy("klucz") from None
        wartosc = p.stdout.strip() if p.returncode == 0 else ""
    else:
        wartosc = env.get(k) or os.environ.get(k) or ("" if re.fullmatch(r"[A-Z_][A-Z0-9_]*", k) else k)
    if not wartosc or not wartosc.isascii() or not wartosc.isprintable():
        raise BladListy("klucz")
    return wartosc


def pobierz(wpis: dict, env: dict[str, str]) -> list[dict]:
    adres, klucz = adres_listy(wpis), _klucz(wpis, env)
    naglowki = {"Accept": "application/json", "User-Agent": "jarvo-hq/modele"}
    if wpis.get("api") == "anthropic-messages":
        naglowki |= {"x-api-key": klucz, "anthropic-version": "2023-06-01"}
    elif klucz:
        naglowki["Authorization"] = f"Bearer {klucz}"
    try:
        with _OTWIERACZ.open(urllib.request.Request(adres, headers=naglowki), timeout=CZAS_S) as r:
            tresc = r.read(ODPOWIEDZ_MAKS + 1)
    except urllib.error.HTTPError as e:
        e.close()
        raise BladListy(str(e.code)) from None
    except (OSError, ValueError, http.client.HTTPException):
        raise BladListy("siec") from None
    if len(tresc) > ODPOWIEDZ_MAKS:
        raise BladListy("rozmiar")
    try:
        dane = json.loads(tresc)
    except ValueError:
        raise BladListy("json") from None
    return modele_z_odpowiedzi(dane, klucz)


# ---------------------------------------------------------------------------------------------- models.yml

def _linie(tekst: str) -> list[str]:
    return re.findall(r"[^\n]*\n|[^\n]+", tekst)


def _wciecie(linia: str) -> int:
    return len(linia) - len(linia.lstrip(" "))


def _tresc(linia: str) -> bool:
    s = linia.strip()
    return bool(s) and not s.startswith("#")


def _pole(linie: list[str], od: int, nazwa: str) -> int:
    """Numer linii pola `nazwa` bezpośrednio pod linią `od` (blokowy YAML)."""
    wciecie = None
    for i in range(od + 1, len(linie)):
        if not _tresc(linie[i]):
            continue
        w = _wciecie(linie[i])
        if w <= _wciecie(linie[od]):
            break
        wciecie = w if wciecie is None else wciecie
        if w == wciecie and linie[i].lstrip().partition(":")[0].strip("'\"") == nazwa:
            return i
    raise BladListy("yaml")


def _nowy_wpis(m: dict, w: str, eol: str, dopisek: str) -> str:
    """Linie nowego modelu; pole, którego dostawca nie podał, zostaje dla omp (katalog, potem próba możliwości)."""
    def liczba(zrodlo: object, *pola: str) -> int | None:
        for p in pola if isinstance(zrodlo, dict) else ():
            v = zrodlo.get(p)
            if isinstance(v, int) and not isinstance(v, bool) and 0 < v < 2**31:
                return v
        return None

    def slownik(*pola: str) -> dict:
        x: Any = m
        for p in pola:
            x = x.get(p) if isinstance(x, dict) else None
        return x if isinstance(x, dict) else {}

    def pierwszy(*wartosci: object) -> bool | None:
        return next((v for v in wartosci if isinstance(v, bool)), None)

    def w_liscie(lista: object, *szukane: str) -> bool | None:
        return any(x in szukane for x in lista) if isinstance(lista, list) else None

    okno = liczba(m, "context_length", "contextWindow", "context_window", "max_model_len", "max_input_tokens")
    najwiecej = liczba(m, "max_output_tokens", "maxTokens", "max_completion_tokens", "max_tokens") \
        or liczba(m.get("top_provider"), "max_completion_tokens")
    obraz = pierwszy(m.get("supports_vision"), slownik("capabilities", "image_input").get("supported"),
                     w_liscie(m.get("input"), "image"), w_liscie(m.get("input_modalities"), "image"),
                     w_liscie(slownik("architecture").get("input_modalities"), "image"))
    myslenie = pierwszy(m.get("reasoning"), m.get("supports_reasoning"), slownik("capabilities", "thinking").get("supported"),
                        w_liscie(m.get("supported_parameters"), "reasoning", "reasoning_effort"))
    nazwa = next((x.strip() for x in (m.get("display_name"), m.get("name")) if isinstance(x, str) and x.strip()
                  and x.isprintable()), m["id"])[:80]
    pola = [("id", json.dumps(m["id"], ensure_ascii=False)), ("name", json.dumps(nazwa + dopisek, ensure_ascii=False))]
    if okno:
        pola.append(("contextWindow", str(okno)))
    if najwiecej and (not okno or najwiecej <= okno):
        pola.append(("maxTokens", str(najwiecej)))
    if obraz is not None:
        pola.append(("input", "[text, image]" if obraz else "[text]"))
    if myslenie is not None:
        pola.append(("reasoning", "true" if myslenie else "false"))
    return "".join(f"{w}{'- ' if i == 0 else '  '}{k}: {v}{eol}" for i, (k, v) in enumerate(pola))


def polacz(tekst: str, slug: str, lista: list[dict], dopisek: str = "") -> tuple[str, list[str]]:
    """Nowa treść models.yml po liście dostawcy i jego wycofane modele. Zmieniają się tylko linie modeli tego
    dostawcy; wynik musi dać się wczytać jako stary plik z nową listą, inaczej BladListy("yaml")."""
    oczekiwane = _wczytaj_yaml(tekst)
    linie = _linie(tekst)
    providers = next((i for i, x in enumerate(linie) if re.fullmatch(r"providers:\s*(#.*)?", x.rstrip())), None)
    if providers is None:
        raise BladListy("yaml")
    pole = _pole(linie, _pole(linie, providers, slug), "models")
    pocz, koniec = pole + 1, len(linie)
    for i in range(pocz, len(linie)):
        if _tresc(linie[i]) and (_wciecie(linie[i]) < _wciecie(linie[pole]) or (
                _wciecie(linie[i]) == _wciecie(linie[pole]) and not linie[i].lstrip().startswith("- "))):
            koniec = i
            break
    while koniec > pocz and not _tresc(linie[koniec - 1]) and not linie[koniec - 1].startswith(ARCHIWUM):
        koniec -= 1                                  # komentarz przed następnym dostawcą zostaje przy nim
    blok = [x.removeprefix(ARCHIWUM) for x in linie[pocz:koniec]]
    pierwsza = next((x for x in blok if _tresc(x)), None)
    if pierwsza is None:
        raise BladListy("yaml")
    w = _wciecie(pierwsza)
    granice = [i for i, x in enumerate(blok) if _wciecie(x) == w and x.lstrip().startswith("- ")] + [len(blok)]
    if len(granice) == 1:
        raise BladListy("yaml")
    eol = "\r\n" if "\r\n" in tekst else "\n"
    u_dostawcy = {m["id"] for m in lista}
    aktywne = {str(m.get("id")) for m in oczekiwane["providers"][slug]["models"] if isinstance(m, dict)}
    wynik, modele, wycofane, znane = [*linie[:pocz], *blok[:granice[0]]], [], [], set()
    wpisy, ostatnie = [], {}
    for a, b in zip(granice, granice[1:]):
        wpis = _wczytaj_yaml("".join(blok[a:b]))
        i = str(wpis[0]["id"]) if isinstance(wpis, list) and len(wpis) == 1 and isinstance(wpis[0], dict) \
            and wpis[0].get("id") is not None else None
        if i is None:
            raise BladListy("yaml")
        wpisy.append((a, b, i, wpis[0]))
        ostatnie[i] = a
    for a, b, i, model in wpisy:
        oryginal = linie[pocz + a:pocz + b]
        if oryginal[0].startswith(ARCHIWUM) and (i in aktywne or a != ostatnie[i]):
            # Po ponownym wycofaniu ręcznego wpisu dawny wariant pozostaje tylko komentarzem.
            if i in aktywne and i not in u_dostawcy:
                wynik += ["# " + x if x.startswith(ARCHIWUM) else x for x in oryginal]
            else:
                wynik += oryginal
            continue
        if i in znane:
            raise BladListy("yaml")
        znane.add(i)
        if i in u_dostawcy:
            modele.append(model)
            wynik += blok[a:b]
        else:
            wycofane.append(i)
            wynik += [ARCHIWUM + x if _tresc(x) else x for x in blok[a:b]]
    for m in lista:
        if m["id"] in znane or not model_rozmowy(m):
            continue
        if not wynik[-1].endswith("\n"):
            wynik.append(eol)
        dodany = _nowy_wpis(m, " " * w, eol, dopisek)
        modele += _wczytaj_yaml(dodany)
        wynik.append(dodany)
    nowy = "".join(wynik + linie[koniec:])
    oczekiwane["providers"][slug]["models"] = modele
    if _wczytaj_yaml(nowy) != oczekiwane:
        raise BladListy("yaml")
    return nowy, wycofane


# ---------------------------------------------------------------------------------------------- praca w tle

class Odswiezanie:
    """`klucze`: moduł klucze_omp (zapis atomowy, blokada models.yml), `wpisy`: () → wpisy sesji omp, `env`: wpis →
    zmienne z jego kluczami, `program`: () → omp. `zlec` nigdy nie czeka na sieć ani na plik blokady."""

    def __init__(self, *, klucze, wpisy: Callable[[], Iterable[Any]], env: Callable[[Any], dict[str, str]],
                 program: Callable[[], str | None], katalog: Path | None = None, zegar: Callable[[], float] = time.time,
                 log: Callable[[str], None] | None = None):
        self.klucze, self.wpisy, self.env, self.program, self.zegar = klucze, wpisy, env, program, zegar
        self._katalog = katalog
        self.log = log or (lambda _m: None)
        self._zamek = threading.Lock()
        self._watek: threading.Thread | None = None
        self._terminy: tuple[tuple, float, float] | None = None     # (odcisk plików, termin przy wyborze, termin w tle)

    @property
    def katalog(self) -> Path:
        return self._katalog or self.klucze.katalog_omp()

    def uruchom(self) -> None:
        def petla() -> None:
            while True:
                self.zlec(wybor=False)
                time.sleep(SPRAWDZAJ_S)
        threading.Thread(target=petla, name="jarvo-modele-omp", daemon=True).start()

    def zlec(self, wybor: bool = True) -> bool:
        """Zaczyna odświeżanie, gdy minął czyjś termin (`wybor`: właściciel otworzył okno modeli); True = trwa."""
        with self._zamek:
            if self._watek is not None and self._watek.is_alive():
                return True
            if not self._pora(wybor):
                return False
            self._watek = threading.Thread(target=self._praca, args=(wybor,), name="jarvo-modele-omp-lista", daemon=True)
            self._watek.start()
            return True

    def _praca(self, wybor: bool) -> None:
        try:
            self.odswiez(wybor)
        except (OSError, BladListy) as e:
            self.log(f"jarvo-hq: lista modeli omp: {e.kod if isinstance(e, BladListy) else type(e).__name__}")

    # ------------------------------------------------------------------- stan i terminy
    def stan(self) -> dict:
        try:
            d = json.loads((self.katalog / PLIK_STANU).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return {}
        return {k: v for k, v in d.items() if isinstance(v, dict)} if isinstance(d, dict) else {}

    def _zapisz_stan(self, stan: dict) -> None:
        self.klucze._zapisz(self.katalog / PLIK_STANU, json.dumps(stan, ensure_ascii=False), 0o600)

    def _czytaj_yml(self) -> str:
        try:
            return (self.katalog / PLIK_YML).read_bytes().decode("utf-8")
        except UnicodeDecodeError:
            raise BladListy("yaml") from None

    def _dostawcy(self, tekst: str) -> dict[str, dict]:
        d = _wczytaj_yaml(tekst)
        d = d.get("providers") if isinstance(d, dict) else None
        return {str(k): v for k, v in d.items() if _obslugiwany(v)} if isinstance(d, dict) else {}

    @staticmethod
    def _termin(h: dict, wpis: dict, wybor: bool) -> float:
        krotko = WYBOR_DISCOVERY_S if wpis.get("discovery") else WYBOR_S
        if bledy := int(h.get("bledy") or 0):
            odstep = min(krotko * 2 ** min(bledy - 1, 10), BLAD_DISCOVERY_MAKS_S if wpis.get("discovery") else BLAD_MAKS_S)
        else:
            odstep = krotko if wybor else TLO_S
        ostatnio = max(float(h.get("proba") or 0), float(h.get("czas") or 0))
        return ostatnio + odstep if ostatnio else 0.0

    def _pora(self, wybor: bool) -> bool:
        def odcisk(p: Path) -> tuple | None:
            try:
                s = p.stat()
            except OSError:
                return None
            return s.st_ino, s.st_mtime_ns, s.st_size
        pliki = (odcisk(self.katalog / PLIK_YML), odcisk(self.katalog / PLIK_STANU))
        if pliki[0] is None:
            return False
        if self._terminy is None or self._terminy[0] != pliki:
            try:
                dostawcy = self._dostawcy(self._czytaj_yml())
            except (OSError, BladListy):
                dostawcy = {}                        # uszkodzony plik: do poprawki właściciela nie ma czego odświeżać
            stan = self.stan()
            terminy = [min((self._termin(stan.get(n, {}), w, x) for n, w in dostawcy.items()), default=float("inf"))
                       for x in (True, False)]
            self._terminy = (pliki, *terminy)
        return self.zegar() >= self._terminy[1 if wybor else 2]

    def odcisk(self) -> tuple:
        """Zmienia się po każdym udanym odświeżeniu: katalog modeli panelu czyta wtedy listę omp na nowo."""
        return tuple(sorted((n, h["czas"]) for n, h in self.stan().items() if h.get("czas")))

    def po_zapisie(self, slug: str) -> None:
        """Właściciel zapisał nowy klucz dostawcy: poprzednia odmowa i odstęp prób już go nie dotyczą. Trwające
        pytanie ze starym kluczem kończy się wcześniej, bo trzyma blokadę; czeka na nie wątek, nie trasa."""
        threading.Thread(target=self._zapomnij, args=(slug,), name="jarvo-modele-omp-klucz", daemon=True).start()

    def _zapomnij(self, slug: str) -> None:
        with self.klucze._flock(self.katalog / ".models.jarvo.refresh.lock"):
            stan = self.stan()
            if stan.pop(slug, None) is not None:
                self._zapisz_stan(stan)

    # ------------------------------------------------------------------- odświeżenie
    def odswiez(self, wybor: bool = True) -> None:
        with self.klucze._flock(self.katalog / ".models.jarvo.refresh.lock"):   # drugi panel czeka i sprawdza termin
            dostawcy = self._dostawcy(self._czytaj_yml())
            stan = self.stan()
            for slug, wpis in dostawcy.items():
                h = stan.get(slug, {})
                teraz = self.zegar()
                if teraz < self._termin(h, wpis, wybor):
                    continue
                stan[slug] = {**h, "proba": teraz}   # przed siecią: przerwany proces nie pyta od razu drugi raz
                self._zapisz_stan(stan)
                try:
                    wycofane = self._z_kluczem_sesji(wpis, lambda env, s=slug, w=wpis: self._jeden(s, w, env))
                    stan[slug] = {"czas": teraz, "wycofane": wycofane, "discovery": bool(wpis.get("discovery"))}
                except BladListy as e:
                    if e.kod == "zmiana":            # właściciel edytował plik w trakcie: następna okazja, bez kary
                        stan[slug] = h
                    else:
                        stan[slug] = {**h, "proba": teraz, "bledy": int(h.get("bledy") or 0) + 1, "blad": e.kod}
                    self.log(f"jarvo-hq: lista modeli omp {slug}: {e.kod}")
                self._zapisz_stan(stan)

    def _z_kluczem_sesji(self, wpis: dict, proba: Callable[[dict[str, str]], list[str]]) -> list[str]:
        """Klucz tej samej zmiennej może być inny w każdej sesji: odmowa jednego nie przekreśla pozostałych."""
        zmienna, sprawdzone, blad = wpis.get("apiKey"), set(), None
        dziedziczy = False
        for w in self.wpisy():
            if getattr(w, "blad", ""):
                continue
            if zmienna not in (getattr(w, "sekrety", None) or {}):
                dziedziczy = True
                continue
            env = self.env(w)
            if not env.get(zmienna) or env[zmienna] in sprawdzone:
                continue
            sprawdzone.add(env[zmienna])
            try:
                return proba(env)
            except BladListy as e:
                if e.kod != "klucz" and e.kod not in ODMOWY:
                    raise
                blad = e
        if blad is not None:
            wspolny = os.environ.get(zmienna) if dziedziczy and isinstance(zmienna, str) else None
            if not wspolny or wspolny in sprawdzone:
                raise blad
        return proba({})

    def _jeden(self, slug: str, wpis: dict, env: dict[str, str]) -> list[str]:
        if not wpis.get("discovery"):
            return self._scal(slug, wpis, pobierz(wpis, env))
        try:
            r = subprocess.run([self.program() or "omp", "models", "refresh", slug], capture_output=True, timeout=PROGRAM_S,
                               stdin=subprocess.DEVNULL, env={**os.environ, **env})
            ok = r.returncode == 0 and b"discovery failed" not in r.stderr   # omp 19.8.4: stara lista i kod 0
        except (OSError, subprocess.SubprocessError):
            ok = False
        odkrywanie = wpis["discovery"]
        if isinstance(odkrywanie, dict) and odkrywanie.get("type") == "openai-models-list":
            try:                                     # omp przy odmowie zostaje przy starej liście i nie mówi dlaczego
                pobierz(wpis, env)
            except BladListy as e:
                if e.kod in ODMOWY or not ok:
                    raise
        if not ok:                                   # dostawca odpowiada, ale lista omp została stara
            raise BladListy("omp")
        return []

    def _scal(self, slug: str, wpis: dict, lista: list[dict]) -> list[str]:
        with self.klucze._flock(self.katalog / ".models.yml.jarvo.lock"):
            tekst = self._czytaj_yml()
            if self._dostawcy(tekst).get(slug) != wpis:
                raise BladListy("zmiana")
            nowy, wycofane = polacz(tekst, slug, lista, " (klucz API)" if slug == self.klucze.ANTHROPIC_KLUCZ else "")
            if nowy != tekst:
                plik = self.katalog / PLIK_YML
                self.klucze._zapisz(plik, nowy, self.klucze._tryb(plik, 0o600))
            return wycofane

    # ------------------------------------------------------------------- okno wyboru
    def oznacz(self, modele: list[dict], grupy: list[dict], brak_w_katalogu: bool) -> None:
        """`wycofany` przy modelu tej rozmowy i `blad_konta` przy dostawcy, który odmówił. `brak_w_katalogu`: modelu
        rozmowy nie ma na pełnej, świeżej liście omp (dostawca z `discovery` nie ma w pliku komentarza)."""
        stan = self.stan()
        for g in grupy:
            if stan.get(g.get("slug"), {}).get("blad") in ODMOWY:
                g["blad_konta"] = True
        for m in modele:
            if not m.get("biezacy"):
                continue
            slug, _, i = str(m.get("model") or "").partition("/")
            h = stan.get(slug, {})
            if i in (h.get("wycofane") or ()) or (brak_w_katalogu and h.get("discovery") and h.get("czas") and not h.get("blad")):
                m["wycofany"] = True
