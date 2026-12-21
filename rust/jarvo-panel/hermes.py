"""Prywatne wywołania API Hermesa. Jedno żądanie z procesu panelu na stdin, bez serwera HTTP."""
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


def wywolaj(operacja, dane):
    dostawca = dane.get('dostawca', '')
    if operacja == 'status':
        os.environ['HERMES_HOME'] = str(katalog_profilu(dane['profil']))
        from hermes_cli import auth
        wpis = auth._registry_lookup(dostawca)
        typ = getattr(wpis, 'auth_type', '') or ''
        oauth = dostawca in auth.OAUTH_PROVIDER_FLOWS or typ.startswith('oauth')
        stan = auth.get_auth_status(dostawca) or {}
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
    if operacja == 'modele':
        from hermes_cli.models_catalog_static import _PROVIDER_MODELS
        modele = _PROVIDER_MODELS.get(dostawca)
        if not modele and dostawca == 'openai-codex':
            from hermes_cli.codex_models import DEFAULT_CODEX_MODELS
            return DEFAULT_CODEX_MODELS
        return modele or []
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
    raise ValueError('Nieznana operacja')


def main():
    try:
        with contextlib.redirect_stdout(sys.stderr):
            zadanie = json.load(sys.stdin)
            wynik = wywolaj(zadanie['operacja'], zadanie['dane'])
            odpowiedz = json.dumps({'wynik': wynik}, allow_nan=False)
    except Exception as blad:
        odpowiedz = json.dumps({'blad': type(blad).__name__})
    print(odpowiedz)


if __name__ == '__main__':
    main()
