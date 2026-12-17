"""Mózg floty z aplikacji (docs/HQ.md „Pierwsze spotkanie”): klucz API wklejony w karcie „Mózg” albo logowanie ChatGPT.

- **Dostawcy.** Lista z rejestru Hermesa (katalog(): `hermes_cli.auth.PROVIDER_REGISTRY` i profile
  `providers.list_providers()`, np. OpenRouter i Command Code): każdy dostawca logowany kluczem API z publicznym adresem
  https (bez lokalnych, bez adresu z konfiguracji i bez tych, których klucza Hermes nie sprawdza listą modeli).
  Poza procesem Hermesa (testy) zostają OpenRouter, Anthropic i OpenAI (ZAPAS).
- **Rozpoznanie.** Dostawcę zgadujemy po przedrostku klucza (PRZEDROSTKI: `sk-or-` OpenRouter, `sk-ant-` Anthropic,
  `AIza` Google AI Studio, inne `sk-` OpenAI…); właściciel może wybrać innego z listy (`dostawca` w zapytaniu).
  Klucz ma 16–300 znaków `[A-Za-z0-9_.-]`; inny kształt = nie zapisujemy.
- **Sprawdzenie.** Jedno zapytanie do dostawcy bez generowania (sprawdzenie()): lista modeli albo konto (OpenRouter
  `/api/v1/key`, Command Code `/alpha/billing/credits`, GitHub `/user`: ich listy modeli są publiczne); 200 i 429 =
  klucz działa, 401/403 = zły, reszta (brak sieci, 5xx) = nie wiadomo, więc nie zapisujemy.
- **Zapis.** Klucz idzie do głównego `.env` (`<HERMES_HOME>/.env`, plik 600, na Windows ACL właściciela) pod pierwszą
  zmienną klucza dostawcy z rejestru; share_keys.py rozdaje go agentom (wątek wtyczki i jednorazowe `sync` od razu).
  Wartość klucza nie trafia do dziennika, odpowiedzi ani wyjątku.
- **Przełączenie floty.** Każdy profil floty (fleet.json wtyczki) dostaje zestaw dostawcy z `fleet.yaml` (`modele`),
  a dostawca bez zestawu domyślny model Hermesa (`get_default_model_for_provider`, inaczej pierwszy z `fallback_models`
  profilu) na wszystkich poziomach: `model.provider/default` (poziom agenta), `delegation.provider/model` (poziom
  delegacji), model kompilacji skarbca (`auxiliary.jarvo_wiedza`) i `fallback_providers` zestawu (brak = bez
  zapasowego); profil główny dostaje model `fast`. ruamel zachowuje komentarze (bez ruamel PyYAML, jak
  fleetlib.rt_yaml); zapis atomowy.
- **Trwałość.** Wybór ląduje w `<HERMES_HOME>/jarvo/state/dostawca-modeli.json` razem z `JARVO_MODEL_PROVIDER`
  ostatniego buildu (`nad`, z BUILD.json) i zestawem (`zestaw`, gdy fleet.yaml go nie ma); build przy każdej
  aktualizacji stosuje go, dopóki jarvo.env się nie zmieni (fleetlib.Fleet.apply_app_choice). Kalibracja SOUL pod
  rodzinę modelu dochodzi przy najbliższej aktualizacji.
- **Własne narzędzie z subskrypcją.** narzedzia(): dostawcy Hermesa typu CLI (`external_process`, ACP przez stdio:
  `copilot-acp` Hermesa, `agy-acp` i `omp-acp` z wtyczki modeli jarvo-dostawcy) z zainstalowanym programem;
  sprawdz_cli() robi krótką sesję próbną (`session/new`, bez generowania), podlacz_cli() przełącza flotę na model
  domyślny programu. Poświadczenia trzyma program; tu nikt ich nie czyta.
Testy: tests/test_mozg.py.
"""

from __future__ import annotations

import functools
import importlib.util
import io
import json
import os
import re
import sys
import tempfile
import time
from pathlib import Path
from typing import Callable

# zapas bez Hermesa (testy, narzędzia poza dashboardem); w dashboardzie lista idzie z rejestru Hermesa (katalog())
ZAPAS = (
    {"id": "anthropic", "nazwa": "Anthropic", "zmienna": "ANTHROPIC_API_KEY", "url": "https://api.anthropic.com",
     "modele_url": "https://api.anthropic.com/v1/models", "domyslny": "", "rejestracja": ""},
    {"id": "openai-api", "nazwa": "OpenAI", "zmienna": "OPENAI_API_KEY", "url": "https://api.openai.com/v1",
     "modele_url": "https://api.openai.com/v1/models", "domyslny": "", "rejestracja": ""},
    {"id": "openrouter", "nazwa": "OpenRouter", "zmienna": "OPENROUTER_API_KEY", "url": "https://openrouter.ai/api/v1",
     "modele_url": "https://openrouter.ai/api/v1/models", "domyslny": "", "rejestracja": ""},
)
# przedrostek klucza → dostawca Hermesa (tylko zgadnięcie, od najdłuższego; front dostaje tę listę z GET /app/klucz)
PRZEDROSTKI = (("sk-or-", "openrouter"), ("sk-ant-", "anthropic"), ("sk-kimi-", "kimi-coding"),
               ("github_pat_", "copilot"), ("gho_", "copilot"), ("nvapi-", "nvidia"), ("AIza", "gemini"),
               ("xai-", "xai"), ("hf_", "huggingface"), ("sk-", "openai-api"))
# dostawcy z publiczną listą modeli: klucz sprawdzamy kontem
KONTO = {"openrouter": "https://openrouter.ai/api/v1/key",
         "commandcode": "https://api.commandcode.ai/alpha/billing/credits",
         "commandcode-anthropic": "https://api.commandcode.ai/alpha/billing/credits",
         "copilot": "https://api.github.com/user"}
CHATGPT = "openai-codex"
KLUCZ_RE = re.compile(r"^[A-Za-z0-9_.\-]{16,300}$")
ID_RE = re.compile(r"^[a-z0-9][a-z0-9._-]{0,63}$")
LINIA_RE = re.compile(r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=")
CZAS_S = 12.0


class BladMozgu(Exception):
    """kod: nieznany_klucz | nieznany_dostawca | klucz_odrzucony | brak_polaczenia | brak_zestawu | zapis."""

    def __init__(self, kod: str):
        super().__init__(kod)
        self.kod = kod


def _zmienne_klucza(zmienne) -> tuple[str, ...]:
    return tuple(v for v in zmienne or () if not (v.endswith("_BASE_URL") or v.endswith("_URL")))


def _z_hermesa() -> list[dict]:
    """Dostawcy z kluczem API z rejestru Hermesa: wbudowane wiersze PROVIDER_REGISTRY i profile wtyczek (OpenRouter
    jest tylko w profilach). ImportError poza procesem Hermesa."""
    from hermes_cli.auth import PROVIDER_REGISTRY  # noqa: PLC0415
    from providers import get_provider_profile, list_providers  # noqa: PLC0415
    try:
        from hermes_cli.models import get_default_model_for_provider  # noqa: PLC0415
    except ImportError:
        get_default_model_for_provider = lambda _d: ""  # noqa: E731

    wiersze = [(p.id, p.name, p.auth_type, p.api_key_env_vars, p.inference_base_url) for p in PROVIDER_REGISTRY.values()]
    wiersze += [(pp.name, pp.display_name or pp.name, pp.auth_type, pp.env_vars, pp.base_url) for pp in list_providers()]
    wynik, byly = [], set()
    for pid, nazwa, rodzaj, zmienne, url in wiersze:
        zmienne = _zmienne_klucza(zmienne)
        if pid in byly or rodzaj != "api_key" or not zmienne or not str(url or "").startswith("https://"):
            continue
        byly.add(pid)
        pp = get_provider_profile(pid)
        if pp is not None and not getattr(pp, "supports_health_check", True):
            continue                                  # klucza nie da się sprawdzić bez generowania (Xiaomi MiMo)
        url = str(url).rstrip("/")
        try:
            domyslny = get_default_model_for_provider(pid) or ""
        except Exception:
            domyslny = ""
        wynik.append({"id": pid, "nazwa": str(nazwa), "zmienna": zmienne[0], "url": url,
                      "modele_url": getattr(pp, "models_url", "") or f"{url}/models",
                      "domyslny": domyslny or next(iter(getattr(pp, "fallback_models", ()) or ()), ""),
                      "rejestracja": getattr(pp, "signup_url", "") or ""})
    return sorted(wynik, key=lambda d: d["nazwa"].lower())


@functools.lru_cache(maxsize=1)
def katalog() -> tuple[dict, ...]:
    """Dostawcy do wyboru w karcie „Mózg” (rejestr Hermesa, raz na proces); poza Hermesem ZAPAS."""
    try:
        return tuple(_z_hermesa()) or ZAPAS
    except ImportError:
        return ZAPAS


def znajdz(pid: str | None, kat=None) -> dict | None:
    """Dostawca z katalogu (albo z `kat`) po id."""
    return next((d for d in (katalog() if kat is None else kat) if d["id"] == pid), None)


def rozpoznaj(klucz: str, kat=None) -> str | None:
    """Dostawca zgadnięty po przedrostku klucza (tylko z katalogu) albo None (zły kształt, nieznany przedrostek)."""
    k = (klucz or "").strip()
    if not KLUCZ_RE.match(k):
        return None
    return next((pid for p, pid in PRZEDROSTKI if k.startswith(p) and znajdz(pid, kat)), None)


def _http_get(url: str, naglowki: dict) -> int:
    import httpx
    with httpx.Client(timeout=httpx.Timeout(CZAS_S, connect=6.0), follow_redirects=False) as c:
        return c.get(url, headers=naglowki).status_code


def sprawdzenie(d: dict, klucz: str) -> tuple[str, dict]:
    """(adres, nagłówki) jednego taniego zapytania bez generowania; klucz tylko w nagłówku. Przepisania jak w
    `hermes doctor` (hermes_cli/doctor_connectivity.py): Anthropic `x-api-key`, Gemini `x-goog-api-key`, klucze Kimi Code
    (`sk-kimi-`) na api.kimi.com/coding, bramy `…/anthropic` (MiniMax) na sąsiednie `…/v1`."""
    pid, url = d["id"], d["modele_url"]
    if pid == "anthropic":
        return "https://api.anthropic.com/v1/models", {"x-api-key": klucz, "anthropic-version": "2023-06-01"}
    if pid in KONTO:
        url = KONTO[pid]
    elif "generativelanguage.googleapis.com" in url:
        return f"{url}?pageSize=1", {"x-goog-api-key": klucz}
    elif pid == "kimi-coding" and klucz.startswith("sk-kimi-"):
        return "https://api.kimi.com/coding/v1/models", {"Authorization": f"Bearer {klucz}",
                                                         "User-Agent": "claude-code/0.1.0"}
    elif d["url"].endswith("/anthropic"):
        url = d["url"][: -len("/anthropic")] + "/v1/models"
    return url, {"Authorization": f"Bearer {klucz}"}


def sprawdz(d: dict, klucz: str, *, get: Callable[[str, dict], int] = _http_get) -> str:
    """"ok" | "zly" | "siec". Błąd połączenia nie niesie klucza (nagłówki nie trafiają do komunikatu)."""
    url, naglowki = sprawdzenie(d, klucz)
    naglowki.setdefault("User-Agent", "jarvo-mozg/1.0")
    try:
        kod = get(url, naglowki)
    except Exception:
        return "siec"
    if kod in (200, 429):
        return "ok"
    if kod in (401, 403):
        return "zly"
    return "siec"


def zestaw_dla(flota: dict, d: dict) -> dict | None:
    """Zestaw poziomów dostawcy: z fleet.yaml albo domyślny model Hermesa na wszystkich poziomach; None = brak."""
    z = ((flota.get("modele") or {}).get("zestawy") or {}).get(d["id"])
    if isinstance(z, dict) and z:
        return dict(z)
    m = d.get("domyslny")
    return {"frontier": m, "strong": m, "fast": m} if m else None


def _przenosne():
    """przenosne.py wtyczki (załadowany przez plugin_api jako jarvo_hq_przenosne albo z pliku obok)."""
    mod = sys.modules.get("jarvo_hq_przenosne")
    if mod is None:
        spec = importlib.util.spec_from_file_location("jarvo_hq_przenosne", Path(__file__).with_name("przenosne.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["jarvo_hq_przenosne"] = mod
        spec.loader.exec_module(mod)
    return mod


def _zapisz_atomowo(sciezka: Path, tekst: str, tryb: int) -> None:
    """Zapis przez plik tymczasowy obok i rename; końce linii „\\n” także na Windows (plik czyta Hermes), tryb
    przez przenosne.tryb_pliku (0600 na Windows = ACL tylko dla właściciela)."""
    sciezka.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=str(sciezka.parent), prefix=f".{sciezka.name}.")
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as f:
            f.write(tekst)
        _przenosne().tryb_pliku(tmp, tryb)
        _przenosne().zastap(tmp, sciezka)      # .env czyta co chwilę wątek wspólnych kluczy (share_keys.py)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def ustaw_zmienna(env: Path | str, nazwa: str, wartosc: str, *, flota: bool = False) -> None:
    """`nazwa=wartosc` w pliku .env: pierwsze przypisanie zamienione, kolejne usunięte, brak = dopisane na końcu.
    Reszta pliku bez zmian; plik 600."""
    env = Path(env)
    try:
        linie = env.read_text(encoding="utf-8").splitlines()
    except FileNotFoundError:
        linie = []
    wynik, jest = [], False
    # scripts/merge_env.py rozpoznaje wybór właściciela. Zapis znacznika i klucza jest atomowy.
    znacznik = f"# jarvo:panel {nazwa}"
    for linia in linie:
        if flota and linia == znacznik:
            continue
        m = LINIA_RE.match(linia)
        if m and m.group(1) == nazwa:
            if not jest:
                wynik.append(f"{nazwa}={wartosc}")
                jest = True
            continue
        wynik.append(linia)
    if not jest:
        wynik.append(f"{nazwa}={wartosc}")
    if flota:
        wynik.append(znacznik)
    _zapisz_atomowo(env, "\n".join(wynik) + "\n", 0o600)


def _yaml() -> tuple[Callable[[str], object], Callable[[object], str]]:
    """(load, dump) tekstu YAML: ruamel zachowuje komentarze i cudzysłowy (środowisko Hermesa), bez niego PyYAML
    (jak fleetlib.rt_yaml)."""
    try:
        from ruamel.yaml import YAML
    except ImportError:
        import yaml

        return yaml.safe_load, lambda dane: yaml.safe_dump(dane, allow_unicode=True, sort_keys=False)
    y = YAML()
    y.preserve_quotes = True
    y.width = 4096

    def dump(dane) -> str:
        buf = io.StringIO()
        y.dump(dane, buf)
        return buf.getvalue()
    return y.load, dump


def _ustaw_profil(cfg_path: Path, dostawca: str, zestaw: dict, poziom: str, poziom_delegacji: str | None,
                  zapasowy: dict | None, *, glowny: bool = False) -> bool:
    load, dump = _yaml()
    try:
        cfg = load(cfg_path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return False
    if not isinstance(cfg, dict):
        return False
    model = cfg.get("model")
    if not isinstance(model, dict):
        if glowny:
            return False
        cfg["model"] = model = {}
    model["provider"] = dostawca
    model["default"] = zestaw.get(poziom) or zestaw.get("fast")
    model.pop("base_url", None)                       # adres poprzedniego dostawcy skierowałby zapytania nie tam
    if not glowny:
        deleg = cfg.get("delegation")
        if isinstance(deleg, dict) and "provider" in deleg:
            deleg["provider"] = dostawca
            deleg["model"] = zestaw.get(poziom_delegacji or "fast") or zestaw.get("fast")
        aux = cfg.get("auxiliary")
        if isinstance(aux, dict) and isinstance(aux.get("jarvo_wiedza"), dict) and "model" in aux["jarvo_wiedza"]:
            aux["jarvo_wiedza"]["model"] = zestaw.get("frontier") or model["default"]
        if zapasowy:
            cfg["fallback_providers"] = [{"provider": zapasowy["provider"], "model": zapasowy["model"]}]
        else:
            cfg.pop("fallback_providers", None)
    tryb = cfg_path.stat().st_mode & 0o777
    _zapisz_atomowo(cfg_path, dump(cfg), tryb)
    return True


def przelacz(home: Path | str, flota: dict, dostawca: str, zestaw: dict | None = None) -> list[str]:
    """Flota na zestaw `dostawca` (fleet.json → `modele`, albo `zestaw` podany wprost). Zwraca nazwy zmienionych
    profili ("default" = główny)."""
    home = Path(home)
    modele = flota.get("modele") or {}
    zestaw = zestaw or (modele.get("zestawy") or {}).get(dostawca)
    if not isinstance(zestaw, dict) or not zestaw:
        raise BladMozgu("brak_zestawu")
    zapasowy = (modele.get("zapasowe") or {}).get(dostawca)
    zapasowy = zapasowy if isinstance(zapasowy, dict) and zapasowy.get("provider") and zapasowy.get("model") else None
    zmienione = []
    for a in flota.get("agents") or []:
        nazwa = str(a.get("name") or "")
        if not re.match(r"^[a-z0-9-]+$", nazwa):
            continue
        if _ustaw_profil(home / "profiles" / nazwa / "config.yaml", dostawca, zestaw, a.get("model_tier") or "strong",
                         a.get("delegation_tier"), zapasowy):
            zmienione.append(nazwa)
    if _ustaw_profil(home / "config.yaml", dostawca, zestaw, "fast", None, None, glowny=True):
        zmienione.append("default")
    return zmienione


def zapisz_wybor(stan: Path | str, dostawca: str, build_json: Path | str | None, zestaw: dict | None = None) -> dict:
    """Wybór dla następnego buildu: `nad` = JARVO_MODEL_PROVIDER z BUILD.json (None, gdy stary build bez `modele`);
    `zestaw` tylko dla dostawcy, którego fleet.yaml nie zna (build dopisuje go wtedy do `models.presets`)."""
    nad = None
    if build_json:
        try:
            nad = (json.loads(Path(build_json).read_text(encoding="utf-8")).get("modele") or {}).get("env")
        except (OSError, ValueError, AttributeError):
            nad = None
    wybor = {"dostawca": dostawca, "nad": nad, "kiedy": time.strftime("%Y-%m-%dT%H:%M:%S%z")}
    if zestaw:
        wybor["zestaw"] = dict(zestaw)
    _zapisz_atomowo(Path(stan), json.dumps(wybor, ensure_ascii=False, indent=1) + "\n", 0o644)
    return wybor


def podlacz_klucz(klucz: str, *, home: Path | str, flota: dict, stan: Path | str, build_json: Path | str | None,
                  dostawca: str | None = None, kat=None, get: Callable[[str, dict], int] = _http_get,
                  rozdaj: Callable[[Path, str], object] | None = None) -> dict:
    """Cały krok „Wklej klucz”: dostawca (wybrany z listy albo zgadnięty po przedrostku), sprawdzenie, zapis, rozdanie
    agentom, przełączenie floty, trwały wybór. `kat`: katalog dostawców (None = katalog()). Zwraca {dostawca, nazwa,
    profile}; błąd = BladMozgu(kod)."""
    klucz = (klucz or "").strip()
    if not KLUCZ_RE.match(klucz):
        raise BladMozgu("nieznany_klucz")
    if dostawca:
        d = znajdz(dostawca, kat) if ID_RE.match(dostawca) else None
        if d is None:
            raise BladMozgu("nieznany_dostawca")
    else:
        d = znajdz(rozpoznaj(klucz, kat), kat)
        if d is None:
            raise BladMozgu("nieznany_klucz")
    zestaw = zestaw_dla(flota, d)
    if zestaw is None:
        raise BladMozgu("brak_zestawu")
    wynik = sprawdz(d, klucz, get=get)
    if wynik == "zly":
        raise BladMozgu("klucz_odrzucony")
    if wynik != "ok":
        raise BladMozgu("brak_polaczenia")
    home = Path(home)
    z_floty = d["id"] in ((flota.get("modele") or {}).get("zestawy") or {})
    # nowy klucz dostawcy, na którym flota już jest: tylko klucz (17.12: przełączenie na zestaw z fleet.yaml zabrało
    # modele z jarvo.env i zapasowego u innego dostawcy, więc Jarvo bez kredytów u głównego padł od razu)
    ten_sam = d["id"] == (flota.get("modele") or {}).get("domyslny")
    try:
        ustaw_zmienna(home / ".env", d["zmienna"], klucz, flota=True)
        if rozdaj is not None:
            rozdaj(home, d["zmienna"])
        profile = [] if ten_sam else przelacz(home, flota, d["id"], zestaw)
        if not ten_sam:
            zapisz_wybor(stan, d["id"], build_json, None if z_floty else zestaw)
    except BladMozgu:
        raise
    except Exception:
        raise BladMozgu("zapis") from None
    return {"dostawca": d["id"], "nazwa": d["nazwa"], "profile": profile}


def podlacz_chatgpt(*, home: Path | str, flota: dict, stan: Path | str, build_json: Path | str | None) -> dict:
    """Po zalogowaniu ChatGPT (Hermes, kod urządzenia): flota na openai-codex, jeśli jeszcze na nim nie jest."""
    try:
        profile = przelacz(home, flota, CHATGPT)
        zapisz_wybor(stan, CHATGPT, build_json)
    except BladMozgu:
        raise
    except Exception:
        raise BladMozgu("zapis") from None
    return {"dostawca": CHATGPT, "nazwa": "ChatGPT", "profile": profile}


# ------------------------------------------------------------------ własne narzędzie z subskrypcją (CLI przez ACP)

def narzedzia() -> list[dict]:
    """Dostawcy Hermesa typu CLI (`auth_type="external_process"`: wbudowany copilot-acp i agy-acp, omp-acp z wtyczki
    jarvo-dostawcy), których program jest zainstalowany: [{id, nazwa, opis, polecenie}]. Poza Hermesem pusto."""
    try:
        from hermes_cli.auth import PROVIDER_REGISTRY, resolve_external_process_provider_credentials  # noqa: PLC0415
        from providers import get_provider_profile  # noqa: PLC0415
    except ImportError:
        return []
    wynik, byly = [], set()
    for p in list(PROVIDER_REGISTRY.values()):
        if p.id in byly or p.auth_type != "external_process":
            continue
        byly.add(p.id)
        try:
            spec = resolve_external_process_provider_credentials(p.id)
        except Exception:                             # programu nie ma (missing_external_process_cli)
            continue
        if not str(spec.get("base_url") or "").startswith("acp://"):
            continue
        pp = get_provider_profile(p.id)
        wynik.append({"id": p.id, "nazwa": getattr(pp, "display_name", "") or p.name,
                      "opis": getattr(pp, "description", "") or "", "polecenie": Path(str(spec["command"])).name})
    return sorted(wynik, key=lambda d: d["nazwa"].lower())


def sprawdz_cli(pid: str, log: Callable[[str], None] | None = None) -> list[str] | None:
    """Krótka sesja ACP programu (`session/new`, bez generowania; `sprawdz` profilu z wtyczki jarvo-dostawcy, inaczej
    fetch_models Hermesa): modele albo None, gdy program nie wstaje albo nie jest zalogowany. Powód porażki idzie do
    `log` (sam typ wyjątku: treść mogłaby nieść wyjście programu). Poświadczeń programu nie czytamy."""
    try:
        from providers import get_provider_profile  # noqa: PLC0415
        pp = get_provider_profile(pid)
        if pp is None:
            return None
        if hasattr(pp, "sprawdz"):
            return pp.sprawdz(30.0)
        return pp.fetch_models(timeout=30.0)
    except Exception as e:
        if log is not None:
            log(f"jarvo-hq: mózg: sesja próbna {pid}: {type(e).__name__}")
        return None


def podlacz_cli(pid: str, *, home: Path | str, flota: dict, stan: Path | str, build_json: Path | str | None,
                lista: Callable[[], list[dict]] = narzedzia,
                sprawdz: Callable[[str], list[str] | None] = sprawdz_cli) -> dict:
    """Flota na program z subskrypcją: tylko z listy `narzedzia()` i tylko po udanej sesji próbnej (`sprawdz`).
    Model: zestaw z fleet.yaml albo „model domyślny programu” (id dostawcy) na wszystkich poziomach."""
    d = next((x for x in lista() if x["id"] == pid), None) if ID_RE.match(pid or "") else None
    if d is None:
        raise BladMozgu("nieznany_dostawca")
    if sprawdz(pid) is None:
        raise BladMozgu("cli_nie_dziala")
    zestaw = zestaw_dla(flota, {"id": pid, "domyslny": pid})
    z_floty = pid in ((flota.get("modele") or {}).get("zestawy") or {})
    try:
        profile = przelacz(home, flota, pid, zestaw)
        zapisz_wybor(stan, pid, build_json, None if z_floty else zestaw)
    except BladMozgu:
        raise
    except Exception:
        raise BladMozgu("zapis") from None
    return {"dostawca": pid, "nazwa": d["nazwa"], "profile": profile}
