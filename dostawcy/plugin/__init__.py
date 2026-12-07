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

from typing import Any

from providers import register_provider
from providers.base import ProviderProfile


class ProfilACP(ProviderProfile):
    """Program z serwerem ACP na stdio; logowanie i modele należą do programu."""

    def create_client(self, **client_kwargs: Any) -> Any:
        from agent.copilot_acp_client import CopilotACPClient

        wlasny = self.name

        class KlientACP(CopilotACPClient):
            def _create_chat_completion(self, *, model: str | None = None, **kw: Any) -> Any:
                return super()._create_chat_completion(model=None if model == wlasny else model, **kw)

        return KlientACP(**client_kwargs)

    def sprawdz(self, timeout: float = 20.0) -> list[str]:
        """Modele z `session/new` krótkiej sesji (bez generowania); wyjątek = programu nie ma, nie odpowiada albo nie
        jest zalogowany (panel loguje jego typ)."""
        from hermes_cli.auth import resolve_external_process_provider_credentials

        creds = resolve_external_process_provider_credentials(self.name)
        client = self.create_client(api_key=creds.get("api_key"), base_url=creds.get("base_url"),
                                    command=creds.get("command"), args=creds.get("args"))
        return client.list_models(timeout_seconds=timeout) or [self.name]

    def fetch_models(self, *, api_key: str | None = None, base_url: str | None = None,
                     timeout: float = 20.0) -> list[str] | None:
        try:
            return self.sprawdz(timeout)
        except Exception:
            return None


def _profil(nazwa: str, wyswietlana: str, opis: str, program: str, argumenty: tuple, zmienna: str) -> ProfilACP:
    return ProfilACP(
        name=nazwa, api_mode="chat_completions", env_vars=(), base_url=f"acp://{nazwa.split('-')[0]}",
        auth_type="external_process", display_name=wyswietlana, description=opis, process_command=program,
        process_args=argumenty, process_command_env_vars=(f"JARVO_{zmienna}_ACP_COMMAND",),
        process_args_env_var=f"JARVO_{zmienna}_ACP_ARGS", supports_model_listing=True, fallback_models=(nazwa,))


register_provider(_profil("agy-acp", "Antigravity (agy)", "Antigravity CLI z subskrypcją Google przez ACP", "agy",
                          ("acp",), "AGY"))
register_provider(_profil("omp-acp", "omp", "omp z jego logowaniami subskrypcją przez ACP", "omp", ("acp",), "OMP"))
