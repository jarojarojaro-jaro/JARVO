"""Klucz API dla jednej sesji omp z panelu (docs/HQ.md „Klucz API dla sesji omp”): „Dodaj model” w rozmowie z rozmówcą
na omp (Operator, Kernel) dodaje klucz tej sesji, nie flocie Hermesa.

`POST /omp/klucze` `{sesja, dostawca, klucz, url?, nazwa?}` (tylko panel, ochrona zapisu `ochrona.Trasa`):

1. sprawdza klucz jednym tanim zapytaniem do dostawcy (lista modeli albo opis klucza, bez generowania; zgodny z OpenAI:
   `GET <url>/models`); 401 i 403 = zły klucz, nic się nie zapisuje;
2. kładzie go w sejfie `<dane>/jarvo/konfig/omp-klucze/<sesja>-<dostawca omp>.env` (`ZMIENNA=wartość`, plik 600,
   katalog 700, obok innych sekretów `konfig/`);
3. dopisuje `ZMIENNA → plik` do `panel.sekrety` wpisu sesji w `konfig/sesje.json` (zapis atomowy pod flockiem,
   wartości w sesje.json nie ma); skrzynka (jarvo/sesje_omp.py) daje zmienną procesowi omp sesji (`env_sekretow`),
   a przed każdą turą czyta `panel.sekrety` na nowo i przy zmianie startuje nowy proces omp (rozmowa zostaje);
4. dla Anthropic i dostawcy zgodnego z OpenAI dopisuje dostawcę do `models.yml` omp z `apiKey` = NAZWA zmiennej
   (nigdy wartość). Anthropic: w omp zapisane logowanie OAuth wygrywa z kluczem ze zmiennej środowiska
   (omp://providers.md „Credentials and precedence”: klucz z models.yml > OAuth > zmienna), więc klucz dostaje
   osobnego dostawcę `anthropic-klucz`, którego modele idą zawsze na klucz (płatne za tokeny).

Wartość klucza nie wraca w odpowiedzi, w dzienniku ani w błędzie (błędy przez `utajnij`). Moduł sam z biblioteki
standardowej i PyYAML (tylko do sprawdzenia models.yml; plik zmienia się wstawką tekstu, komentarze zostają)."""
from __future__ import annotations

import asyncio
import json
import os
import re
import tempfile
import urllib.error
import urllib.request
from contextlib import contextmanager
from pathlib import Path
from typing import Any, Callable

try:                                                 # trasa w procesie dashboardu; bez FastAPI zostaje sama logika
    from fastapi import Request
    from pydantic import Field
except ImportError:
    Request = Field = None

try:
    import fcntl
except ImportError:                                  # Windows: sesje omp tylko na POSIX
    fcntl = None

SEJF = "omp-klucze"
CZAS_S = 15.0
ANTHROPIC_KLUCZ = "anthropic-klucz"
NAZWA_RE = re.compile(r"[a-z][a-z0-9-]{1,30}")
ZMIENNA_RE = re.compile(r"[A-Z_][A-Z0-9_]*")
# dostawca formularza → zmienna środowiska omp (omp://providers.md, tabela „Core providers”) i dostawca w katalogu omp
DOSTAWCY: dict[str, dict[str, str]] = {
    "anthropic": {"nazwa": "Anthropic", "zmienna": "ANTHROPIC_API_KEY", "omp": ANTHROPIC_KLUCZ},
    "openai": {"nazwa": "OpenAI", "zmienna": "OPENAI_API_KEY", "omp": "openai"},
    "google": {"nazwa": "Google Gemini", "zmienna": "GEMINI_API_KEY", "omp": "google"},
    "openrouter": {"nazwa": "OpenRouter", "zmienna": "OPENROUTER_API_KEY", "omp": "openrouter"},
    "zgodny": {"nazwa": "zgodny z OpenAI", "zmienna": "", "omp": ""},
}
MODELE_MAKS = 40


class BladKlucza(Exception):
    def __init__(self, status: int, kod: str, pl: str, en: str):
        super().__init__(kod)
        self.status, self.kod, self.pl, self.en = status, kod, pl, en


def katalog_omp() -> Path:
    """Katalog agenta omp (`PI_CODING_AGENT_DIR`, domyślnie ~/.omp/agent): tam `models.yml`."""
    return Path(os.environ.get("PI_CODING_AGENT_DIR") or Path.home() / ".omp" / "agent")


# ---------------------------------------------------------------------------------------------- dane z formularza

def plan(dostawca: str, klucz: str, url: str = "", nazwa: str = "") -> dict[str, str]:
    """Sprawdzone pola formularza: {dostawca, omp (dostawca w omp), zmienna, url, nazwa}. Zły wpis = BladKlucza 422."""
    if dostawca not in DOSTAWCY:
        raise BladKlucza(422, "zly_dostawca", "Nie znam takiego dostawcy.", "Unknown provider.")
    if not (8 <= len(klucz) <= 512) or not klucz.isascii() or not klucz.isprintable() or any(c.isspace() for c in klucz):
        raise BladKlucza(422, "zly_klucz", "To nie wygląda na klucz API (bez spacji, 8 do 512 znaków).",
                         "This does not look like an API key (no spaces, 8 to 512 characters).")
    d = {"dostawca": dostawca, "omp": DOSTAWCY[dostawca]["omp"], "zmienna": DOSTAWCY[dostawca]["zmienna"],
         "url": "", "nazwa": DOSTAWCY[dostawca]["nazwa"]}
    if dostawca != "zgodny":
        return d
    url = url.strip().rstrip("/")
    m = re.fullmatch(r"(https?)://([^/?#\s@]+)(/[^?#\s]*)?", url)
    if not m or len(url) > 300:
        raise BladKlucza(422, "zly_url", "Podaj adres API, np. https://api.dostawca.com/v1.",
                         "Enter the API address, e.g. https://api.provider.com/v1.")
    slug = re.sub(r"[^a-z0-9]+", "-", nazwa.strip().lower()).strip("-")
    slug = slug[:-4] if slug.endswith("-api") else slug
    if not NAZWA_RE.fullmatch(slug) or slug.startswith(("anthropic", "openai", "google", "openrouter")):
        raise BladKlucza(422, "zla_nazwa", "Podaj krótką nazwę dostawcy (litery i cyfry, np. Numes).",
                         "Enter a short provider name (letters and digits, e.g. Numes).")
    return {**d, "omp": f"{slug}-api", "zmienna": f"{slug.upper().replace('-', '_')}_API_KEY", "url": url,
            "nazwa": nazwa.strip()[:40]}


# ---------------------------------------------------------------------------------------------- sprawdzenie u dostawcy

def zapytanie(p: dict[str, str], klucz: str) -> urllib.request.Request:
    """Jedno tanie zapytanie bez generowania: lista modeli (Anthropic, OpenAI, Gemini, zgodny) albo opis klucza
    (OpenRouter: jego lista modeli jest publiczna, więc nie sprawdza klucza). Klucz tylko w nagłówku, nigdy w adresie."""
    d = p["dostawca"]
    if d == "anthropic":
        return urllib.request.Request("https://api.anthropic.com/v1/models?limit=100",
                                      headers={"x-api-key": klucz, "anthropic-version": "2023-06-01"})
    if d == "google":
        return urllib.request.Request("https://generativelanguage.googleapis.com/v1beta/models?pageSize=1",
                                      headers={"x-goog-api-key": klucz})
    adres = {"openai": "https://api.openai.com/v1/models", "openrouter": "https://openrouter.ai/api/v1/key"}.get(d) \
        or f"{p['url']}/models"
    return urllib.request.Request(adres, headers={"Authorization": f"Bearer {klucz}"})


def sprawdz(p: dict[str, str], klucz: str, otworz: Callable[..., Any] | None = None) -> dict:
    """Odpowiedź dostawcy (JSON, {} gdy inna) albo BladKlucza: 401/403 = `odrzucony`, inny kod = `dostawca`, brak
    połączenia = `siec`. Opis błędu nigdy nie niesie klucza (tylko kod HTTP albo rodzaj błędu)."""
    otworz = otworz or urllib.request.urlopen
    try:
        with otworz(zapytanie(p, klucz), timeout=CZAS_S) as r:
            tresc = r.read(2 * 1024 * 1024)
    except urllib.error.HTTPError as e:
        if e.code in (401, 403):
            raise BladKlucza(422, "odrzucony", f"{p['nazwa']} odrzucił ten klucz ({e.code}). Nic nie zapisałem.",
                             f"{p['nazwa']} rejected this key ({e.code}). Nothing was saved.") from None
        raise BladKlucza(502, "dostawca", f"{p['nazwa']} odpowiedział kodem {e.code}. Nic nie zapisałem.",
                         f"{p['nazwa']} answered with code {e.code}. Nothing was saved.") from None
    except (urllib.error.URLError, OSError, ValueError) as e:
        raise BladKlucza(502, "siec", f"Nie połączyłem się z {p['nazwa']} ({type(e).__name__}). Nic nie zapisałem.",
                         f"Could not reach {p['nazwa']} ({type(e).__name__}). Nothing was saved.") from None
    try:
        d = json.loads(tresc or b"{}")
    except ValueError:
        return {}
    return d if isinstance(d, dict) else {}


# ---------------------------------------------------------------------------------------------- pliki

@contextmanager
def _flock(plik: Path):
    plik.parent.mkdir(parents=True, exist_ok=True)
    with open(plik, "a") as f:
        if fcntl is not None:
            fcntl.flock(f, fcntl.LOCK_EX)
        try:
            yield
        finally:
            if fcntl is not None:
                fcntl.flock(f, fcntl.LOCK_UN)


def _zapisz(cel: Path, tresc: str, tryb: int) -> None:
    """Cały plik naraz z trybem `tryb` od pierwszego bajtu (czytelnik widzi starą albo nową treść)."""
    fd, tmp = tempfile.mkstemp(prefix=f".{cel.name}.", suffix=".tmp", dir=str(cel.parent))
    try:
        if os.name != "nt":
            os.fchmod(fd, tryb)
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as f:
            f.write(tresc)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, cel)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def _tryb(plik: Path, domyslny: int) -> int:
    try:
        return plik.stat().st_mode & 0o777
    except OSError:
        return domyslny


def zapisz_sejf(konfig: Path, sesja: str, p: dict[str, str], klucz: str) -> Path:
    sejf = konfig / SEJF
    sejf.mkdir(mode=0o700, parents=True, exist_ok=True)
    if os.name != "nt":
        os.chmod(sejf, 0o700)
    plik = sejf / f"{sesja}-{p['omp']}.env"
    _zapisz(plik, f"{p['zmienna']}={klucz}\n", 0o600)
    return plik


def dopisz_sekret(konfig: Path, sesja: str, zmienna: str, plik: Path) -> None:
    """`panel.sekrety[zmienna] = plik` we wpisie sesji (sesje.json: wcięcie 1, polskie znaki wprost, tryb pliku zostaje)."""
    cel = konfig / "sesje.json"
    with _flock(konfig / ".sesje.json.lock"):
        surowe = json.loads(cel.read_text(encoding="utf-8"))
        surowe = surowe if isinstance(surowe, dict) else {}
        wpis = next((v for k, v in surowe.items() if str(k).strip().lower() == sesja), None)
        if not isinstance(wpis, dict) or not isinstance(wpis.get("panel"), dict):
            raise BladKlucza(404, "brak_sesji", "Nie ma takiej sesji omp.", "No such omp session.")
        sekrety = wpis["panel"].get("sekrety")
        if not isinstance(sekrety, dict):
            sekrety = wpis["panel"]["sekrety"] = {}
        sekrety[zmienna] = str(plik)
        _zapisz(cel, json.dumps(surowe, ensure_ascii=False, indent=1) + "\n", _tryb(cel, 0o600))


def _napis(s: str) -> str:
    return json.dumps(s, ensure_ascii=False)          # napis JSON to poprawny napis YAML w cudzysłowie


def blok_dostawcy(p: dict[str, str], modele: list[dict], wciecie: int) -> list[str]:
    """Linie dostawcy do `providers:` w models.yml; `apiKey` to nazwa zmiennej środowiska sesji."""
    w1, w2, w3 = " " * wciecie, " " * (2 * wciecie), " " * (3 * wciecie)
    linie = [f"{w1}{p['omp']}:",
             f"{w2}# dodany z panelu Jarvo (klucz dla sesji omp): wartość tylko w zmiennej {p['zmienna']} procesu sesji"]
    if p["dostawca"] == "anthropic":
        linie += [f"{w2}baseUrl: https://api.anthropic.com", f"{w2}api: anthropic-messages", f"{w2}auth: apiKey",
                  f"{w2}apiKey: {_napis(p['zmienna'])}", f"{w2}models:"]
        for m in modele:
            linie += [f"{w3}- id: {_napis(m['id'])}", f"{w3}  name: {_napis(m['name'])}", f"{w3}  reasoning: true",
                      f"{w3}  input: [text, image]"]
            if m.get("contextWindow"):
                linie.append(f"{w3}  contextWindow: {int(m['contextWindow'])}")
        return linie
    return linie + [f"{w2}baseUrl: {_napis(p['url'])}", f"{w2}api: openai-completions",
                    f"{w2}apiKey: {_napis(p['zmienna'])}", f"{w2}discovery:", f"{w3}type: openai-models-list",
                    f"{w3}injectV1: false"]


def modele_anthropic(odpowiedz: dict, okna: Callable[[str], int] | None = None) -> list[dict]:
    """Modele z odpowiedzi `GET /v1/models` (id, display_name) z oknem kontekstu z katalogu omp (gdy go zna)."""
    wynik = []
    for m in odpowiedz.get("data") or []:
        if isinstance(m, dict) and isinstance(m.get("id"), str) and re.fullmatch(r"claude-[a-z0-9.-]{1,60}", m["id"]):
            nazwa = str(m.get("display_name") or m["id"])[:60]
            wynik.append({"id": m["id"], "name": f"{nazwa} (klucz API)", "contextWindow": (okna or (lambda _i: 0))(m["id"])})
    return wynik[:MODELE_MAKS]


def plan_models_yml(tekst: str, p: dict[str, str], modele: list[dict]) -> str | None:
    """Nowa treść models.yml z dostawcą `p['omp']` (None = już jest taki sam). Dostawca o tej nazwie z innym
    `apiKey` albo adresem = BladKlucza 409 (nic nie nadpisujemy). Wstawka zaraz pod `providers:`, reszta pliku
    (komentarze, kolejność) zostaje; wynik musi się dać wczytać i mieć tego dostawcę."""
    import yaml  # noqa: PLC0415  (PyYAML: środowisko Hermesa i testy)

    try:
        dane = yaml.safe_load(tekst) if tekst.strip() else {}
    except yaml.YAMLError:
        raise BladKlucza(409, "models_yml", "models.yml omp ma błąd składni: popraw go w terminalu, nic nie zapisałem.",
                         "omp's models.yml has a syntax error: fix it in a terminal, nothing was saved.") from None
    dane = dane if isinstance(dane, dict) else {}
    dostawcy = dane.get("providers")
    jest = dostawcy.get(p["omp"]) if isinstance(dostawcy, dict) else None
    if jest is not None:
        if isinstance(jest, dict) and jest.get("apiKey") == p["zmienna"] and (not p["url"] or jest.get("baseUrl") == p["url"]):
            return None
        raise BladKlucza(409, "zajeta_nazwa", f"W models.yml omp jest już dostawca „{p['omp']}” z innym ustawieniem. "
                         "Wybierz inną nazwę.", f"omp's models.yml already has a provider “{p['omp']}” set up "
                         "differently. Pick another name.")
    linie = tekst.splitlines()
    gdzie = next((i for i, x in enumerate(linie) if re.fullmatch(r"providers:\s*(#.*)?", x)), None)
    if gdzie is None and dostawcy is not None:
        raise BladKlucza(409, "models_yml", "models.yml omp ma „providers” w innej postaci: dopisz dostawcę w terminalu.",
                         "omp's models.yml has “providers” in another form: add the provider in a terminal.")
    if gdzie is None:
        nowe = linie + ["providers:", *blok_dostawcy(p, modele, 2)]
    else:
        dzieci = next((x for x in linie[gdzie + 1:] if x.strip() and not x.lstrip().startswith("#")), "")
        wciecie = (len(dzieci) - len(dzieci.lstrip(" "))) or 2
        nowe = linie[:gdzie + 1] + blok_dostawcy(p, modele, wciecie) + linie[gdzie + 1:]
    wynik = "\n".join(nowe) + "\n"
    spr = yaml.safe_load(wynik)
    if not isinstance(spr, dict) or not isinstance((spr.get("providers") or {}).get(p["omp"]), dict):
        raise BladKlucza(409, "models_yml", "Nie umiem bezpiecznie dopisać dostawcy do models.yml omp.",
                         "Cannot safely add the provider to omp's models.yml.")
    return wynik


def zmienne_dostawcow(models_yml: Path) -> dict[str, str]:
    """Dostawcy z models.yml, których `apiKey` to nazwa zmiennej środowiska: {dostawca: ZMIENNA}. Panel ukrywa ich
    modele w rozmowie, której sesja tej zmiennej nie ma (bez niej omp wysłałby samą nazwę jako klucz)."""
    try:
        import yaml  # noqa: PLC0415

        dane = yaml.safe_load(models_yml.read_text(encoding="utf-8"))
    except Exception:
        return {}
    dostawcy = dane.get("providers") if isinstance(dane, dict) else None
    return {str(k): v["apiKey"] for k, v in (dostawcy or {}).items()
            if isinstance(v, dict) and isinstance(v.get("apiKey"), str) and ZMIENNA_RE.fullmatch(v["apiKey"])} \
        if isinstance(dostawcy, dict) else {}


def zapisz(*, dane: Path, sesja: str, p: dict[str, str], klucz: str, odpowiedz: dict, models_yml: Path,
           okna: Callable[[str], int] | None = None) -> dict:
    """Sprawdzony klucz do sejfu, `panel.sekrety` i (Anthropic, zgodny) models.yml. Najpierw plan models.yml (konflikt
    = nic nie zapisane), potem sejf, models.yml, na końcu sesje.json. Wynik bez wartości klucza."""
    konfig = Path(dane) / "jarvo" / "konfig"
    yml = None
    if p["dostawca"] in ("anthropic", "zgodny"):
        modele = modele_anthropic(odpowiedz, okna) if p["dostawca"] == "anthropic" else []
        if p["dostawca"] == "anthropic" and not modele:
            raise BladKlucza(502, "bez_modeli", "Anthropic nie podał żadnego modelu Claude. Nic nie zapisałem.",
                             "Anthropic listed no Claude model. Nothing was saved.")
        with _flock(models_yml.parent / ".models.yml.jarvo.lock"):
            tekst = models_yml.read_text(encoding="utf-8") if models_yml.is_file() else ""
            yml = plan_models_yml(tekst, p, modele)
            plik = zapisz_sejf(konfig, sesja, p, klucz)
            if yml is not None:
                models_yml.parent.mkdir(parents=True, exist_ok=True)
                _zapisz(models_yml, yml, _tryb(models_yml, 0o644))
    else:
        plik = zapisz_sejf(konfig, sesja, p, klucz)
    dopisz_sekret(konfig, sesja, p["zmienna"], plik)
    return {"dostawca": p["dostawca"], "dostawca_omp": p["omp"], "zmienna": p["zmienna"], "models_yml": yml is not None}


# ---------------------------------------------------------------------------------------------- trasa

def dolacz(router, *, trasy, omp, dane: Path, utajnij: Callable[[str], str], log: Callable[[str], None] | None = None,
           models_yml: Path | None = None, otworz: Callable[..., Any] | None = None, dom: Path | None = None,
           okna: Callable[[str], int] | None = None, po_zapisie: Callable[[str], None] | None = None) -> list[str]:
    """`POST /omp/klucze` na routerze wtyczki (`trasy`: trasy_rozmow, `omp`: omp_sesje). `otworz`: urlopen (testy:
    atrapa), `okna`: id modelu Anthropic → okno z katalogu omp, `po_zapisie(sesja)`: odśwież katalog modeli sesji."""
    log = log or (lambda _m: None)
    Blad = trasy.BladTrasy

    class KluczBody(trasy._Model):
        sesja: str = Field(..., pattern=r"^[a-z0-9][a-z0-9_-]{0,63}$")
        dostawca: str = Field(..., max_length=20)
        klucz: str = Field(..., max_length=600)
        url: str = Field("", max_length=300)
        nazwa: str = Field("", max_length=60)

    def _zrob(b: "KluczBody") -> dict:
        w = omp.wpisy(dane, dom).get(b.sesja)
        if w is None or w.blad:
            raise BladKlucza(404, "brak_sesji", "Nie ma takiej sesji omp.", "No such omp session.")
        p = plan(b.dostawca, b.klucz.strip(), b.url, b.nazwa)
        odp = sprawdz(p, b.klucz.strip(), otworz)
        wynik = zapisz(dane=dane, sesja=w.klucz, p=p, klucz=b.klucz.strip(), odpowiedz=odp,
                       models_yml=models_yml or katalog_omp() / "models.yml", okna=okna)
        return {**wynik, "sesja": w.klucz, "nazwa": w.nazwa}

    @router.api_route("/omp/klucze", methods=["POST"])
    async def klucz_omp(request: Request):
        try:
            b = await trasy.czytaj_cialo(request, KluczBody)
        except Blad as e:
            return trasy.blad(e.status, e.kod, e.komunikat, e.komunikat_en)
        try:
            wynik = await asyncio.to_thread(_zrob, b)
        except BladKlucza as e:
            log(f"jarvo-hq: klucz omp dla sesji {b.sesja} ({b.dostawca}): odmowa {e.kod}")
            return trasy.blad(e.status, e.kod, utajnij(e.pl), utajnij(e.en))
        except Exception as e:                    # nieznany błąd: sam typ, treść mogłaby nieść ścieżki albo dane
            log(f"jarvo-hq: klucz omp dla sesji {b.sesja} ({b.dostawca}): błąd {type(e).__name__}")
            return trasy.blad(500, "blad", "Nie zapisałem klucza (błąd panelu, szczegóły w dzienniku).",
                              "The key was not saved (panel error, details in the log).")
        log(f"jarvo-hq: klucz omp dla sesji {wynik['sesja']}: {wynik['dostawca_omp']} w zmiennej {wynik['zmienna']}"
            + (", dostawca dopisany do models.yml" if wynik["models_yml"] else ""))
        if po_zapisie is not None:
            po_zapisie(wynik["sesja"])
        return {"wynik": wynik}

    return ["POST /omp/klucze"]
