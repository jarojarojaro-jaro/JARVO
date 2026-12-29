"""Klucz API dla jednej sesji omp z panelu (docs/HQ.md „Klucz API dla sesji omp”): „Dodaj model” w rozmowie z rozmówcą
na omp (Operator, Kernel) dodaje klucz tej sesji, nie flocie Hermesa, albo loguje omp subskrypcją (`/omp/logowania`,
Logowanie i SUBSKRYPCJE niżej; logowanie omp jest wspólne dla wszystkich jego sesji).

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
        if isinstance(m, dict) and isinstance(m.get("id"), str) and re.fullmatch(r"[A-Za-z0-9][\w.:-]{0,79}", m["id"]):
            nazwa = str(m.get("display_name") or m["id"])[:60]
            wynik.append({"id": m["id"], "name": f"{nazwa} (klucz API)", "contextWindow": (okna or (lambda _i: 0))(m["id"])})
    return wynik[:MODELE_MAKS]


def plan_models_yml(tekst: str, p: dict[str, str], modele: list[dict]) -> str | None:
    """Nowa treść models.yml z dostawcą `p['omp']` (None = już jest taki sam). Dostawca o tej nazwie z innym
    `apiKey` albo adresem = BladKlucza 409 (nic nie nadpisujemy). Wstawka zaraz pod `providers:`, reszta pliku
    (komentarze, kolejność) zostaje; wynik musi się dać wczytać i mieć tego dostawcę."""
    try:
        import hermes_yaml as yaml  # noqa: PLC0415  (Hermes 1.0: ruamel; PyYAML-a w jego środowisku nie ma)
    except ImportError:
        import yaml  # noqa: PLC0415  (testy i narzędzia poza Hermesem)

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
        try:
            import hermes_yaml as yaml  # noqa: PLC0415
        except ImportError:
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
            raise BladKlucza(502, "bez_modeli", "Anthropic nie podał żadnego modelu. Nic nie zapisałem.",
                             "Anthropic listed no model. Nothing was saved.")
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


# ---------------------------------------------------------------------------------------------- logowanie subskrypcją

# Logowania omp, które da się skończyć z telefonu przez `omp --mode rpc` (omp://rpc.md „Login”: `open_url`, potem
# zwykłe pole `input`), sprawdzone 7.12 na omp 19.4.8: link i kod do wklejenia (Anthropic) albo kod urządzenia
# (ChatGPT, xAI, Kimi), Cursor czeka na stronie. GitHub Copilot pyta o domenę przed linkiem, a RPC tego nie
# przepuszcza („requires interactive prompts”); Google ma w omp tylko klucz API i przejęcie logowania agy.
SUBSKRYPCJE: dict[str, dict[str, str]] = {
    "anthropic": {"nazwa": "Claude", "opis": "abonament Claude Pro albo Max", "sposob": "wklej"},
    "openai-codex-device": {"nazwa": "ChatGPT", "opis": "abonament ChatGPT Plus albo Pro, kod urządzenia", "sposob": "kod"},
    "xai-oauth": {"nazwa": "Grok", "opis": "abonament SuperGrok albo X Premium+", "sposob": "kod"},
    "kimi-code-global": {"nazwa": "Kimi Code", "opis": "abonament Kimi Code", "sposob": "kod"},
    "cursor": {"nazwa": "Cursor", "opis": "konto Cursor", "sposob": "strona"},
}
# logowania omp, których panel nie skończy: powód zamiast ogólnego „w terminalu” (reszta: klucz API albo inny
# formularz omp, który RPC odrzuca)
POWODY: dict[str, str] = {
    "github-copilot": "omp pyta najpierw o adres GitHuba, a z panelu tego nie przekażę",
    "openai-codex": "logowanie z przeglądarką na tym komputerze; z telefonu wybierz ChatGPT wyżej",
    "anthropic-long-lived": "token na rok tworzy się w terminalu",
    "google": "to klucz API Gemini: wklej go w zakładce Klucz API",
    "antigravity-cli": "omp prosi o potwierdzenie ryzyka, a z panelu tego nie przekażę",
    "kiro": "omp pyta o rodzaj konta przed linkiem",
    "perplexity": "omp szuka aplikacji Perplexity na tym komputerze",
    "zai-coding-plan": "logowanie przejmuje adres zcode:// na tym komputerze",
}
LOGOWANIE_S = 660.0                                  # omp czeka na wklejony kod do 10 min
KOD_RE = re.compile(r"\b([A-Z0-9]{4,}(?:-[A-Z0-9]{3,})+)\b")


def argumenty_rpc(program: str) -> list[str]:
    """omp w trybie RPC bez sesji i bez narzędzi: tylko lista logowań i samo logowanie (zapis w magazynie omp)."""
    return [program, "--mode", "rpc", "--no-ui", "--no-session", "--no-tools", "--no-extensions", "--no-skills",
            "--no-lsp"]


class Logowanie:
    """Jeden przebieg `login` w osobnym procesie `omp --mode rpc`. Stan: etap laczy | link | wklej | gotowe | blad,
    `url` (strona logowania), `kod` (kod urządzenia z instrukcji), `instrukcje`, `postep`, `komunikat`. Wklejona
    wartość idzie tylko do stdin omp; nie trafia do stanu, odpowiedzi ani dziennika."""

    def __init__(self, program: str, dostawca: str, *, utajnij: Callable[[str], str], cwd: str | None = None,
                 po_sukcesie: Callable[[], None] | None = None):
        import subprocess
        import threading
        import uuid

        self.id, self.dostawca, self.utajnij, self.po_sukcesie = uuid.uuid4().hex[:16], dostawca, utajnij, po_sukcesie
        self.stan: dict[str, Any] = {"etap": "laczy", "url": "", "kod": "", "instrukcje": "", "postep": "",
                                     "komunikat": "", "prosba": ""}
        self._zamek, self._pytanie = threading.Lock(), None
        self.proc = subprocess.Popen(argumenty_rpc(program), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=subprocess.DEVNULL, text=True, encoding="utf-8", errors="replace",
                                     bufsize=1, cwd=cwd or tempfile.gettempdir(), start_new_session=True)
        self._wyslij({"id": "login", "type": "login", "providerId": dostawca})
        self._zegar = threading.Timer(LOGOWANIE_S, lambda: self.przerwij("Minął czas na zalogowanie."))
        self._zegar.daemon = True
        self._zegar.start()
        threading.Thread(target=self._czytaj, name=f"omp-login-{dostawca}", daemon=True).start()

    def _wyslij(self, ramka: dict) -> None:
        try:
            self.proc.stdin.write(json.dumps(ramka) + "\n")
            self.proc.stdin.flush()
        except (OSError, ValueError):
            pass

    def _ustaw(self, **z) -> None:
        with self._zamek:
            self.stan.update(z)

    def widok(self) -> dict:
        with self._zamek:
            return {"id": self.id, "dostawca": self.dostawca, **self.stan}

    def koniec(self) -> bool:
        return self.stan["etap"] in ("gotowe", "blad")

    def _czytaj(self) -> None:
        with self.proc.stdout:              # stdout omp zamyka ten wątek, jego jedyny czytelnik, po końcu logowania
            for linia in self.proc.stdout:
                try:
                    r = json.loads(linia)
                except ValueError:
                    continue
                if not isinstance(r, dict):
                    continue
                if r.get("type") == "extension_ui_request":
                    metoda = r.get("method")
                    if metoda == "open_url":
                        instr = str(r.get("instructions") or "")[:400]
                        kod = KOD_RE.search(instr)
                        self._ustaw(etap="link", url=str(r.get("url") or "")[:4000], instrukcje=instr,
                                    kod=kod.group(1) if kod else "")
                    elif metoda == "notify":
                        self._ustaw(postep=str(r.get("message") or "")[:300])
                    elif metoda == "input":
                        with self._zamek:
                            self._pytanie = str(r.get("id") or "")
                            self.stan.update(etap="wklej", prosba=str(r.get("title") or "")[:200])
                elif r.get("type") == "response" and r.get("command") == "login":
                    if r.get("success"):
                        if self.po_sukcesie is not None:       # przed „gotowe”: karta zaraz po nim pyta o limity i modele
                            try:
                                self.po_sukcesie()
                            except Exception:
                                pass
                        self._ustaw(etap="gotowe", komunikat="")
                    else:
                        self._ustaw(etap="blad", komunikat=self.utajnij(str(r.get("error") or "")[:300]))
                    self._zakoncz()
                    return
            if not self.koniec():
                self._ustaw(etap="blad", komunikat="omp zakończył się przed końcem logowania.")
            self._zakoncz()

    def wklej(self, wartosc: str) -> bool:
        """Odpowiedź na prośbę omp (kod albo adres strony po zalogowaniu); False = omp o nic nie prosi."""
        with self._zamek:
            pytanie, self._pytanie = self._pytanie, None
            if not pytanie:
                return False
            self.stan.update(etap="link", prosba="")
        self._wyslij({"type": "extension_ui_response", "id": pytanie, "value": wartosc})
        return True

    def przerwij(self, komunikat: str = "Logowanie przerwane.") -> None:
        if not self.koniec():
            self._ustaw(etap="blad", komunikat=komunikat)
        self._zakoncz()

    def _zakoncz(self) -> None:
        self._zegar.cancel()
        try:
            self.proc.stdin.close()
        except (OSError, ValueError):
            pass
        if self.proc.poll() is None:
            try:
                self.proc.terminate()
                self.proc.wait(timeout=5)
            except Exception:
                self.proc.kill()


def dostawcy_logowania(program: str, czas_s: float = 30.0) -> list[dict]:
    """Wszystkie logowania, które ten omp zna (`get_login_providers`): [{id, nazwa, opis, panel, zalogowany}]. `panel`
    = da się skończyć z telefonu (SUBSKRYPCJE, pierwsze na liście); przy reszcie `opis` mówi, czemu tylko terminal."""
    import subprocess
    import threading

    wejscie = json.dumps({"id": "lista", "type": "get_login_providers"}) + "\n"
    p = subprocess.Popen(argumenty_rpc(program), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         stderr=subprocess.DEVNULL, text=True, encoding="utf-8", errors="replace",
                         cwd=tempfile.gettempdir(), start_new_session=True)
    straz = threading.Timer(czas_s, p.kill)              # omp, który nic nie odpowie, nie trzyma trasy
    straz.daemon = True
    straz.start()
    try:
        p.stdin.write(wejscie)
        p.stdin.flush()
        for linia in p.stdout:
            try:
                r = json.loads(linia)
            except ValueError:
                continue
            if isinstance(r, dict) and r.get("type") == "response" and r.get("command") == "get_login_providers":
                znane = {x.get("id"): x for x in (r.get("data") or {}).get("providers") or [] if isinstance(x, dict)}
                dostepne = [x for x in znane.values() if x.get("available", True) and isinstance(x.get("id"), str)]
                panel = [{"id": i, "nazwa": s["nazwa"], "opis": s["opis"], "panel": True,
                          "zalogowany": bool(znane[i].get("authenticated"))}
                         for i, s in SUBSKRYPCJE.items() if i in znane and znane[i].get("available", True)]
                reszta = [{"id": x["id"], "nazwa": str(x.get("name") or x["id"])[:80],
                           "opis": POWODY.get(x["id"], "tylko w terminalu"), "panel": False,
                           "zalogowany": bool(x.get("authenticated"))}
                          for x in dostepne if x["id"] not in SUBSKRYPCJE]
                return panel + reszta
        return []
    finally:
        straz.cancel()
        try:
            p.stdin.close()
        except OSError:
            pass
        p.kill()
        p.wait(timeout=5)


# ---------------------------------------------------------------------------------------------- trasa

def dolacz(router, *, trasy, omp, dane: Path, utajnij: Callable[[str], str], log: Callable[[str], None] | None = None,
           models_yml: Path | None = None, otworz: Callable[..., Any] | None = None, dom: Path | None = None,
           okna: Callable[[str], int] | None = None, po_zapisie: Callable[[str], None] | None = None,
           po_koncie: Callable[[str], None] | None = None) -> list[str]:
    """`POST /omp/klucze` i logowanie subskrypcją `/omp/logowania` na routerze wtyczki (`trasy`: trasy_rozmow, `omp`:
    omp_sesje, program przez `omp.program_omp()`). `otworz`: urlopen (testy: atrapa), `okna`: id modelu Anthropic →
    okno z katalogu omp, `po_zapisie(sesja)`: odśwież katalog modeli sesji (po logowaniu: każdej sesji omp),
    `po_koncie(dostawca omp)`: konto albo klucz się zmieniły, więc limit i odmowa poprzedniego już nie obowiązują
    (po logowaniu subskrypcją "")."""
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
        # Zapis już jest trwały. Awaria odświeżenia katalogu nie oznacza odmowy zapisu ani nie pomija limitów.
        for co, odswiez, cel in (("limity", po_koncie, wynik["dostawca_omp"]), ("katalog", po_zapisie, wynik["sesja"])):
            if odswiez is not None:
                try:
                    odswiez(cel)
                except (OSError, RuntimeError, ValueError) as e:
                    log(f"jarvo-hq: klucz omp zapisany; nie udało się odświeżyć: {co} ({type(e).__name__})")
        return {"wynik": wynik}

    # ------------------------------------------------------------------------------------ logowanie subskrypcją
    # GET /omp/logowania: {dostawcy: [{id, nazwa, sposob, zalogowany}], trwa: stan bieżącego logowania albo null};
    # POST /omp/logowania {dostawca}: start (odpowiedź po linku albo błędzie, najwyżej ~20 s); GET /omp/logowania/{id}:
    # stan; POST /omp/logowania/{id}/kod {kod}: wklejony kod albo adres strony; DELETE /omp/logowania/{id}: przerwij.
    # Logowanie omp jest jedno dla wszystkich jego sesji (Operator, Kernel): zapis w magazynie omp na tym komputerze.
    stan: dict[str, Any] = {"biezace": None, "lista": None, "do": 0.0}

    class LogowanieBody(trasy._Model):
        dostawca: str = Field(..., pattern=r"^[a-z0-9][a-z0-9.-]{0,40}$")

    class KodBody(trasy._Model):
        kod: str = Field(..., min_length=1, max_length=4000)

    def _tylko_panel(request: Request):
        skad = (request.headers.get("sec-fetch-site") or "").strip().lower()
        if skad and skad not in trasy.ODCZYT_ZRODLA:
            return trasy.blad(403, "csrf", "Odmowa odczytu: żądanie nie przyszło z panelu Jarvo.",
                              "Read refused: the request did not come from the Jarvo dashboard.")
        return None

    def _program() -> str:
        p = omp.program_omp()
        if not p:
            raise BladKlucza(503, "brak_omp", "Na tym komputerze nie ma programu omp.", "omp is not installed here.")
        return p

    def _po_logowaniu() -> None:
        stan["do"] = 0.0
        if po_koncie is not None:                 # najpierw limit: błąd odczytu sesji nie zostawia go po starym koncie
            po_koncie("")
        if po_zapisie is not None:
            for w in omp.wpisy(dane, dom).values():
                if not w.blad:
                    po_zapisie(w.klucz)

    def _lista() -> list[dict]:
        import time
        if stan["lista"] is None or stan["do"] < time.monotonic():
            stan["lista"], stan["do"] = dostawcy_logowania(_program()), time.monotonic() + 60
        return stan["lista"]

    def _biezace(lid: str) -> Logowanie:
        b = stan["biezace"]
        if b is None or b.id != lid:
            raise BladKlucza(404, "brak_logowania", "To logowanie już się skończyło. Zacznij od nowa.",
                             "This sign-in has ended. Start again.")
        return b

    def _odp(fn):
        async def owiniete(*a, **kw):
            try:
                return await fn(*a, **kw)
            except Blad as e:
                return trasy.blad(e.status, e.kod, e.komunikat, e.komunikat_en)
            except BladKlucza as e:
                return trasy.blad(e.status, e.kod, utajnij(e.pl), utajnij(e.en))
        import functools
        return functools.wraps(fn)(owiniete)

    @router.api_route("/omp/logowania", methods=["GET"])
    @_odp
    async def logowania(request: Request):
        if (odmowa := _tylko_panel(request)) is not None:
            return odmowa
        b = stan["biezace"]
        return {"dostawcy": await asyncio.to_thread(_lista), "trwa": b.widok() if b and not b.koniec() else None}

    @router.api_route("/omp/logowania", methods=["POST"])
    @_odp
    async def logowanie_start(request: Request):
        b = await trasy.czytaj_cialo(request, LogowanieBody, maks=256)
        if b.dostawca not in SUBSKRYPCJE:
            raise BladKlucza(422, "zly_dostawca", "Tego logowania nie da się zrobić z panelu.",
                             "This sign-in cannot be done from the dashboard.")
        stare = stan["biezace"]
        if stare is not None and not stare.koniec():
            stare.przerwij("Zaczęto inne logowanie.")
        nowe = stan["biezace"] = await asyncio.to_thread(Logowanie, _program(), b.dostawca, utajnij=utajnij,
                                                         po_sukcesie=_po_logowaniu)
        log(f"jarvo-hq: logowanie omp {b.dostawca}: start")
        for _ in range(80):                           # link albo kod urządzenia przychodzi zwykle w 1–5 s
            if nowe.stan["etap"] != "laczy":
                break
            await asyncio.sleep(0.25)
        return nowe.widok()

    @router.api_route("/omp/logowania/{lid}", methods=["GET"])
    @_odp
    async def logowanie_stan(request: Request, lid: str):
        if (odmowa := _tylko_panel(request)) is not None:
            return odmowa
        w = _biezace(lid).widok()
        if w["etap"] in ("gotowe", "blad"):
            log(f"jarvo-hq: logowanie omp {w['dostawca']}: {w['etap']}")
        return w

    @router.api_route("/omp/logowania/{lid}/kod", methods=["POST"])
    @_odp
    async def logowanie_kod(request: Request, lid: str):
        b = await trasy.czytaj_cialo(request, KodBody, maks=8192)
        lg = _biezace(lid)
        if not lg.wklej(b.kod.strip()):
            raise BladKlucza(409, "bez_prosby", "omp teraz nie czeka na kod.", "omp is not waiting for a code now.")
        for _ in range(40):                           # omp sprawdza kod u dostawcy: wynik zwykle po 1–3 s
            if lg.stan["etap"] != "link":
                break
            await asyncio.sleep(0.25)
        return lg.widok()

    @router.api_route("/omp/logowania/{lid}", methods=["DELETE"])
    @_odp
    async def logowanie_przerwij(request: Request, lid: str):
        await asyncio.to_thread(_biezace(lid).przerwij)
        return {"ok": True}

    return ["POST /omp/klucze", "GET /omp/logowania", "POST /omp/logowania", "GET /omp/logowania/{id}",
            "POST /omp/logowania/{id}/kod", "DELETE /omp/logowania/{id}"]
