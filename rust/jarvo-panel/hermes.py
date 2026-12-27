"""Prywatne wywołania API Hermesa dla panelu: jedno żądanie i jedna odpowiedź w każdym wierszu, bez serwera HTTP."""
import contextlib
import json
import os
import re
import sys
from pathlib import Path


def katalog_profilu(profil):
    katalog = Path(os.environ['HERMES_HOME']).resolve() / 'profiles'
    p = Path(profil)
    if not p.is_absolute():
        p = katalog / p
    if not re.fullmatch('[a-z0-9-]+', p.name) or p.name == 'szablon-wlasny' or not p.is_dir():
        raise ValueError('Nieznany profil')
    if p.resolve().parent != katalog.resolve():
        raise ValueError('Profil poza flotą')
    return p


def katalog():
    from hermes_cli.auth import PROVIDER_REGISTRY
    from providers import get_provider_profile, list_providers
    from hermes_cli.models import get_default_model_for_provider

    wpisy = [(p.id, p.name, p.auth_type, p.api_key_env_vars, p.inference_base_url)
             for p in PROVIDER_REGISTRY.values()]
    wpisy.extend((p.name, p.display_name or p.name, p.auth_type, p.env_vars, p.base_url)
                 for p in list_providers())
    wynik = []
    znane = set()
    for pid, nazwa, typ, zmienne, url in wpisy:
        klucz = next((v for v in zmienne or () if not v.endswith('_URL')), None)
        if pid in znane or typ != 'api_key' or not klucz or not str(url).startswith('https://'):
            continue
        znane.add(pid)
        p = get_provider_profile(pid)
        if not getattr(p, 'supports_health_check', True):
            continue
        url = url.rstrip('/')
        try:
            model = get_default_model_for_provider(pid)
        except (KeyError, ValueError):
            model = None
        wynik.append(dict(id=pid, nazwa=str(nazwa), zmienna=klucz, url=url,
                          modele_url=getattr(p, 'models_url', '') or f'{url}/models',
                          domyslny=model or next(iter(getattr(p, 'fallback_models', ()) or ()), ''),
                          rejestracja=getattr(p, 'signup_url', '') or ''))
    return sorted(wynik, key=lambda d: d['nazwa'].lower())


def narzedzia():
    from hermes_cli.auth import PROVIDER_REGISTRY, resolve_external_process_provider_credentials
    from providers import get_provider_profile
    wynik = {}
    for p in PROVIDER_REGISTRY.values():
        if p.auth_type != 'external_process' or p.id in wynik:
            continue
        try:
            spec = resolve_external_process_provider_credentials(p.id)
        except (OSError, ValueError, RuntimeError):
            continue
        if str(spec.get('base_url') or '').startswith('acp://'):
            profil = get_provider_profile(p.id)
            wynik[p.id] = dict(id=p.id, nazwa=getattr(profil, 'display_name', '') or p.name,
                               opis=getattr(profil, 'description', '') or '', polecenie=Path(spec['command']).name)
    return sorted(wynik.values(), key=lambda d: d['nazwa'].lower())


def stan_cli(pid):
    from providers import get_provider_profile
    p = get_provider_profile(pid)
    if p is None:
        return None
    return p.sprawdz(30.0) if hasattr(p, 'sprawdz') else p.fetch_models(timeout=30.0)


def sesje_karty(profil, karta, od):
    """Sesje pracownika karty w state.db jego profilu: Hermes zaczyna je od „# Kanban task <id>”."""
    import sqlite3
    baza = Path(os.environ['HERMES_HOME']).resolve() / 'profiles' / (profil or '-') / 'state.db'
    if not baza.is_file():
        return []
    with contextlib.closing(sqlite3.connect(baza.as_uri() + '?mode=ro', uri=True, timeout=5)) as conn:
        return [s for (s,) in conn.execute(
            "SELECT DISTINCT s.id FROM sessions s JOIN messages m ON m.session_id = s.id "
            "WHERE s.source = 'kanban' AND s.started_at >= ? AND m.role = 'user' AND instr(substr(m.content, 1, 200), ?)",
            (od, karta))]


def usun_karty_sesji(sesje):
    """Karty założone w tych sesjach: archiwum (zatrzymuje pracownika), potem trwałe usunięcie z plikami karty.
    Zwraca [profil, sesja] pracowników; ich sesje kasuje brama."""
    import shutil
    from hermes_cli import kanban_db as kb
    from hermes_cli.kanban_db_connect import connect_closing
    pracownicy = []
    znaki = ','.join('?' * len(sesje))
    for slug in (b['slug'] for b in kb.list_boards()):
        with connect_closing(board=slug) as conn:
            karty = conn.execute(f'SELECT id, assignee, created_at FROM tasks WHERE session_id IN ({znaki})',
                                 list(sesje)).fetchall()
            for karta, profil, utworzona in karty:
                profile = {profil} | {p for (p,) in conn.execute('SELECT profile FROM task_runs WHERE task_id = ?', (karta,))}
                kb.archive_task(conn, karta)
                conn.execute('DELETE FROM task_attachments WHERE task_id = ?', (karta,))
                kb.delete_archived_task(conn, karta)
                for p in sorted(filter(None, profile)):
                    pracownicy.extend([p, s] for s in sesje_karty(p, karta, utworzona))
                for katalog in (kb.task_attachments_dir(karta, slug), kb.workspaces_root(slug) / karta):
                    shutil.rmtree(katalog, ignore_errors=True)
                kb.worker_log_path(karta, board=slug).unlink(missing_ok=True)
    return pracownicy


# operacje czytające sekrety poza własnym zakresem profilu
Z_SEKRETAMI = {'mozg_narzedzia', 'mozg_sprawdz_cli', 'status', 'dostawca', 'plan', 'model_info'}


def zakres(operacja, dane):
    """Zakres sekretów profilu (bez profilu: korzenia danych). Pierwsze wejście w inny profil przełącza Hermesa na wiele
    profili w procesie, a potem każdy odczyt klucza bez zakresu kończy się UnscopedSecretError."""
    if operacja not in Z_SEKRETAMI:
        return contextlib.nullcontext()
    from hermes_cli.web_server_profiles import _config_profile_scope
    return _config_profile_scope(katalog_profilu(dane['profil']).name if dane.get('profil') else None)


def wywolaj(operacja, dane):
    dostawca = dane.get('dostawca', '')
    if operacja == 'mozg_katalog':
        return katalog()
    if operacja == 'mozg_narzedzia':
        return narzedzia()
    if operacja == 'mozg_sprawdz_cli':
        return {'modele': stan_cli(dane['id'])}
    if operacja == 'mozg_shareable_names':
        from hermes_cli.config_defaults import OPTIONAL_ENV_VARS
        from providers import list_providers
        nazwy = {k for k, v in OPTIONAL_ENV_VARS.items() if v.get('category') in ('provider', 'tool')}
        blokada = {'API_SERVER_KEY', 'HERMES_DASHBOARD_BASIC_AUTH_PASSWORD', 'SUDO_PASSWORD'}
        wykluczone = (OPTIONAL_ENV_VARS.keys() - nazwy) | blokada
        for p in list_providers():
            nazwy.update(getattr(p, 'env_vars', ()) or ())
        return {'nazwy': sorted(nazwy - blokada), 'zablokowane': sorted(wykluczone)}
    if operacja in ('status', 'dostawca'):
        from hermes_cli import auth
        wpis = auth._registry_lookup(dostawca)
        typ = getattr(wpis, 'auth_type', '') or ''
        oauth = dostawca in auth.OAUTH_PROVIDER_FLOWS or typ.startswith('oauth')
        stan = auth.get_auth_status(dostawca) or {}
        if operacja == 'dostawca':
            from providers import get_provider_profile
            pp = get_provider_profile(dostawca)
            typ = typ or dane.get('auth_type') or getattr(pp, 'auth_type', '')
            ok = bool(stan.get('logged_in'))
            if oauth or typ.startswith('oauth'):
                return {'sposob': 'oauth', 'polaczony': ok}
            if dane.get('zewnetrzny') or typ == 'external_process':
                return {'sposob': 'zewnetrzny', 'polaczony': ok or bool(stan.get('configured'))}
            if wpis and typ == 'api_key':
                ok = ok or bool(stan.get('configured'))
                if not ok and dostawca == 'anthropic':
                    from hermes_cli.inventory import _anthropic_oauth_credentials_present
                    ok = bool(_anthropic_oauth_credentials_present())
            else:
                from agent.secret_scope import get_secret_str
                nazwy = [v for v in getattr(pp, 'env_vars', ()) or () if not v.endswith('_URL')]
                if not nazwy:
                    return None
                ok = any(get_secret_str(v, '').strip() for v in nazwy)
            return {'sposob': 'klucz', 'polaczony': ok}
        return {'sposob': 'oauth' if oauth else 'klucz' if typ == 'api_key' else 'brak',
                'polaczony': bool(stan.get('logged_in') or stan.get('configured')),
                'zmienne': list(getattr(wpis, 'api_key_env_vars', ()) or ())[:6] if typ == 'api_key' else []}
    if operacja == 'plan':
        from agent.account_usage import fetch_account_usage
        stan = fetch_account_usage(dostawca)
        return {'plan': getattr(stan, 'plan', None), 'windows': [
            {'label': w.label, 'used_percent': w.used_percent,
             'reset_at': w.reset_at.timestamp() if getattr(w, 'reset_at', None) else None}
            for w in getattr(stan, 'windows', ()) or ()]}
    if operacja == 'model_info':
        from hermes_cli.web_routers.models import get_model_info
        from hermes_cli.web_server_profiles import _config_profile_scope
        from hermes_cli.models import model_supports_fast_mode
        profil = katalog_profilu(dane['profil']).name
        info = get_model_info(profile=profil) or {}
        model, provider = info.get('model') or '', info.get('provider') or ''
        okno = info.get('effective_context_length') or 0
        if dane.get('model') and (model, provider) != (dane['model'], dane['provider']):
            from hermes_cli.config import load_config
            from agent.model_metadata import get_model_context_length
            model, provider = dane['model'], dane['provider']
            with _config_profile_scope(profil):
                wpis = (load_config().get('providers') or {}).get(provider.removeprefix('custom:')) or {}
            adres = wpis.get('base_url') or '' if isinstance(wpis, dict) else ''
            okno = get_model_context_length(model=model, base_url=adres, provider=provider, config_context_length=None)
        return dict(model=model, provider=provider, okno=int(okno or 0),
                    fast_dostepny=bool(model and model_supports_fast_mode(model)))
    if operacja == 'modele':
        from hermes_cli.models_catalog_static import _PROVIDER_MODELS
        modele = _PROVIDER_MODELS.get(dostawca)
        if not modele and dostawca == 'openai-codex':
            from hermes_cli.codex_models import DEFAULT_CODEX_MODELS
            return DEFAULT_CODEX_MODELS
        return modele or []
    if operacja == 'rozgrzej':
        # najcięższe importy przed pierwszym otwarciem limitów i komend
        import agent.account_usage, hermes_cli.commands, hermes_cli.inventory, hermes_cli.web_server_profiles  # noqa: E401, F401
        return True
    if operacja == 'rejestr':
        from hermes_cli.commands import COMMAND_REGISTRY
        return [{'nazwa': c.name, 'aliasy': list(c.aliases or ()), 'opis_en': c.description or '',
                 'argumenty': c.args_hint or ''} for c in COMMAND_REGISTRY if not getattr(c, 'cli_only', False)]
    if operacja == 'opcje':
        from hermes_cli.inventory import build_model_options_payload, load_picker_context
        from hermes_cli.web_server_profiles import _config_profile_scope
        with _config_profile_scope(katalog_profilu(dane['profil']).name):
            return build_model_options_payload(load_picker_context(), include_unconfigured=True)
    if operacja == 'zapisz_model':
        from hermes_cli.web_routers.profiles import _write_profile_model
        _write_profile_model(katalog_profilu(dane['profil']), dostawca, dane['model'])
        return True
    if operacja in ('odpowiedz_karty', 'wznow_karte'):
        from hermes_cli import kanban_db as kb, kanban_db_connect as db
        with db.connect_closing(Path(dane['baza'])) as conn:
            conn.execute(dane['warunek'])
            if operacja == 'odpowiedz_karty':
                return kb.add_comment(conn, dane['karta'], 'wlasciciel', dane['tekst'])
            return kb.unblock_task(conn, dane['karta'])
    if operacja == 'usun_karty_sesji':
        return {'sesje': usun_karty_sesji(dane['sesje'])}
    if operacja == 'first_threat_message':
        from approval.threat_patterns import first_threat_message
        return first_threat_message(str(dane.get('tekst') or ''), scope=str(dane.get('scope') or 'strict'))
    raise ValueError('Nieznana operacja')


def _obsluz(tekst):
    try:
        with contextlib.redirect_stdout(sys.stderr):
            zadanie = json.loads(tekst)
            operacja, dane = zadanie['operacja'], zadanie['dane']
            with zakres(operacja, dane):
                wynik = wywolaj(operacja, dane)
            return json.dumps({'wynik': wynik}, allow_nan=False)
    except Exception as blad:
        return json.dumps({'blad': type(blad).__name__})


if __name__ == '__main__':
    for linia in sys.stdin:
        if linia.strip():
            print(_obsluz(linia), flush=True)
