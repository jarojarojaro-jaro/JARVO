"""Własne narzędzia z subskrypcją jako dostawcy modeli Hermesa (docs/HQ.md „Własne narzędzie z subskrypcją”).

Hermes ma jednego dostawcę typu CLI: `copilot-acp` (plugins/model-providers/copilot-acp: `auth_type="external_process"`,
`base_url="acp://…"`, klient `agent.copilot_acp_client.CopilotACPClient` po ACP przez stdio). Rejestr Hermesa przyjmuje
takich dostawców spoza swojego kodu (hermes_cli/auth.py `_external_process_spec`: „out-of-tree providers describe
their binary”; providers/__init__.py czyta `$HERMES_HOME/plugins/<nazwa>/` z `kind: model-provider`). Ta wtyczka
Jarva rejestruje tak dwa programy, które mają serwer ACP i własne logowanie subskrypcją:

- `agy-acp`: Antigravity CLI (`agy acp`, konto główne agy). Nie `agyr acp`: agy-konta woła agy przez
  `subprocess.run(..., capture_output=True)`, więc odpowiedzi ACP czekają w buforze do końca procesu i `initialize`
  nigdy nie dochodzi (Hermes: „Timed out waiting for Copilot ACP response to initialize”, sprawdzone 7.12),
- `omp-acp`: omp (`omp acp`, logowania omp wspólne dla wszystkich jego sesji).

Klient to ten sam CopilotACPClient Hermesa; model równy nazwie dostawcy znaczy „model domyślny programu” (bez
`session/set_model`). Poświadczenia trzyma sam program; Hermes i Jarvo ich nie czytają. Zmienne `JARVO_<X>_ACP_COMMAND`
/ `JARVO_<X>_ACP_ARGS` podmieniają program (testy, inna ścieżka).
"""

import os
import sys
import threading
import time
import types
from typing import Any

from providers import register_provider
from providers.base import ProviderProfile

_KLUCZ_STANU = "_jarvo_dostawcy_acp_stan"
PAMIEC_MODELI_S = 300.0   # wynik list_models wspólny dla wszystkich profili w procesie (logowanie programu jest globalne)
PAMIEC_BLEDU_S = 60.0     # krótkie wyciszenie po błędzie w fetch_models (nie blokuje jawnego sprawdz())
NICE_PROBE = 15           # niższe pierwszeństwo CPU dla prób katalogu modeli na POSIX


def _stan_procesu() -> Any:
    """Wspólny stan dla wszystkich kopii tej wtyczki w procesie (Hermes ładuje wtyczkę osobno na każdy profil)."""
    mod = sys.modules.get(_KLUCZ_STANU)
    if mod is None:
        nowy = types.ModuleType(_KLUCZ_STANU)
        nowy.zamek = threading.Lock()
        nowy.pamiec = {}  # (nazwa, polecenie, tuple(argumenty)) -> (czas_mono, list[str] | None)
        mod = sys.modules.setdefault(_KLUCZ_STANU, nowy)
    return mod


def _obniz_priorytet(proc: Any) -> None:
    """Obniża pierwszeństwo CPU procesu potomnego próby katalogu (POSIX: nice +15; pomijane na Windows)."""
    pid = getattr(proc, "pid", None)
    if not pid or not hasattr(os, "setpriority"):
        return
    try:
        if os.getpriority(os.PRIO_PROCESS, pid) < NICE_PROBE:
            os.setpriority(os.PRIO_PROCESS, pid, NICE_PROBE)
    except OSError:
        pass


class ProfilACP(ProviderProfile):
    """Program z serwerem ACP na stdio; logowanie i modele należą do programu."""

    def create_client(self, **client_kwargs: Any) -> Any:
        from agent.copilot_acp_client import CopilotACPClient

        wlasny = self.name
        niski_priorytet = bool(client_kwargs.pop("niski_priorytet", False))

        class KlientACP(CopilotACPClient):
            def _spawn(self) -> Any:
                proc = super()._spawn()
                if niski_priorytet:
                    _obniz_priorytet(proc)
                return proc

            def _create_chat_completion(self, *, model: str | None = None, **kw: Any) -> Any:
                return super()._create_chat_completion(model=None if model == wlasny else model, **kw)

        return KlientACP(**client_kwargs)

    def _klucz_proby(self, creds: dict[str, Any]) -> tuple[str, str, tuple[str, ...]]:
        return (self.name, str(creds.get("command") or ""), tuple(str(a) for a in (creds.get("args") or ())))

    def _odpytaj_modele(self, creds: dict[str, Any], timeout: float) -> list[str]:
        client = self.create_client(api_key=creds.get("api_key"), base_url=creds.get("base_url"),
                                    command=creds.get("command"), args=creds.get("args"), niski_priorytet=True)
        return client.list_models(timeout_seconds=timeout) or [self.name]

    def sprawdz(self, timeout: float = 20.0) -> list[str]:
        """Modele z `session/new` krótkiej sesji (bez generowania, po kolei w procesie i na nice 15);
        wyjątek = programu nie ma, nie odpowiada albo nie jest zalogowany (panel loguje jego typ)."""
        from hermes_cli.auth import resolve_external_process_provider_credentials

        creds = resolve_external_process_provider_credentials(self.name)
        klucz = self._klucz_proby(creds)
        stan = _stan_procesu()
        with stan.zamek:
            modele = self._odpytaj_modele(creds, timeout)
            stan.pamiec[klucz] = (time.monotonic(), list(modele))
            return modele

    def fetch_models(self, *, api_key: str | None = None, base_url: str | None = None,
                     timeout: float = 20.0) -> list[str] | None:
        """Lista modeli dla katalogu Hermesa: po kolei pod wspólną blokadą procesu, z pamięcią podręczną
        współdzieloną między profilami (żeby SWR, ?refresh=1 i wiele profili nie odpalały procesów ACP naraz)."""
        try:
            from hermes_cli.auth import resolve_external_process_provider_credentials

            creds = resolve_external_process_provider_credentials(self.name)
        except Exception:
            return None
        klucz = self._klucz_proby(creds)
        stan = _stan_procesu()
        with stan.zamek:
            zapis = stan.pamiec.get(klucz)
            if zapis is not None:
                kiedy, modele = zapis
                limit = PAMIEC_MODELI_S if modele is not None else PAMIEC_BLEDU_S
                if time.monotonic() - kiedy < limit:
                    return list(modele) if modele is not None else None
            try:
                modele = self._odpytaj_modele(creds, timeout)
            except Exception:
                stan.pamiec[klucz] = (time.monotonic(), None)
                return None
            stan.pamiec[klucz] = (time.monotonic(), list(modele))
            return modele


def _profil(nazwa: str, wyswietlana: str, opis: str, program: str, argumenty: tuple, zmienna: str) -> ProfilACP:
    return ProfilACP(
        name=nazwa, api_mode="chat_completions", env_vars=(), base_url=f"acp://{nazwa.split('-')[0]}",
        auth_type="external_process", display_name=wyswietlana, description=opis, process_command=program,
        process_args=argumenty, process_command_env_vars=(f"JARVO_{zmienna}_ACP_COMMAND",),
        process_args_env_var=f"JARVO_{zmienna}_ACP_ARGS", supports_model_listing=True, fallback_models=(nazwa,))


register_provider(_profil("agy-acp", "Antigravity (agy)", "Antigravity CLI z subskrypcją Google przez ACP", "agy",
                          ("acp",), "AGY"))
register_provider(_profil("omp-acp", "omp", "omp z jego logowaniami subskrypcją przez ACP", "omp", ("acp",), "OMP"))
