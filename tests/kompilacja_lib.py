"""Kompilacja skarbca: podłączenie zadania pomocniczego Hermesa do modułu natywnego."""
from __future__ import annotations

import contextlib
import importlib.util
import os
import sys
from concurrent.futures import ThreadPoolExecutor
from contextvars import copy_context
from pathlib import Path

_HERE = Path(__file__).resolve().parent
_repo = os.environ.get('JARVO_REPO') or str(_HERE.parent)
if _repo not in sys.path:
    sys.path.append(_repo)
from jarvo.wtyczki import wiedza


def _lib():
    if 'jarvo_wiedza_lib' not in sys.modules:
        spec = importlib.util.spec_from_file_location('jarvo_wiedza_lib', _HERE / 'wiedza_lib.py')
        mod = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = mod
        try:
            spec.loader.exec_module(mod)
        except BaseException:
            sys.modules.pop(spec.name, None)
            raise
    return sys.modules['jarvo_wiedza_lib']


globals().update(wiedza({}, 'kompilacja.stale'))


def _json_z_odpowiedzi(text):
    return wiedza({}, 'kompilacja._json_z_odpowiedzi', text=text)


def home_profilu(profil, env=None):
    return wiedza({}, 'kompilacja.home_profilu', profil=profil,
                  env=None if env is None else {'HERMES_HOME': env.get('HERMES_HOME')})


def model_hermes(max_tokens=2000):
    from agent.auxiliary_client import aux_progress_hook
    zadanie = _lib().zadanie_z_zapasem

    def wywolaj(system, user):
        with aux_progress_hook(lambda: None):
            resp = zadanie('jarvo_wiedza', messages=[{'role': 'system', 'content': system},
                                                     {'role': 'user', 'content': user}],
                           max_tokens=max_tokens, temperature=0.1)
        try:
            ch = (resp['choices'] if isinstance(resp, dict) else resp.choices)[0]
            msg = ch['message'] if isinstance(ch, dict) else ch.message
            tekst = msg['content'] if isinstance(msg, dict) else msg.content
            return tekst if isinstance(tekst, str) else ''
        except (KeyError, AttributeError, IndexError, TypeError):
            return ''
    return wywolaj


def model_profilu(profil, max_tokens=2000):
    home = home_profilu(profil)
    if home:
        os.environ['HERMES_HOME'] = home
    src = os.environ.get('HERMES_SRC')
    if src and src not in sys.path and Path(src).is_dir():
        sys.path.insert(0, src)
    with contextlib.suppress(ImportError):
        from hermes_cli.env_loader import load_hermes_dotenv
        load_hermes_dotenv(hermes_home=Path(os.environ['HERMES_HOME']) if os.environ.get('HERMES_HOME') else None)
    return model_hermes(max_tokens)


class _Hermes:
    def __init__(self, model=None):
        self.model = model

    def profil(self, nazwa):
        try:
            self.model = model_profilu(nazwa)
        except Exception as e:
            return str(e)

    def wywolaj(self, system, user, max_tokens, szybko=False):
        try:
            return self.model(system, user)
        except Exception as e:
            return {'blad_typ': type(e).__name__, 'blad_tekst': str(e)}

    def fala(self, argumenty):
        with ThreadPoolExecutor(max_workers=len(argumenty)) as pula:
            zadania = [pula.submit(copy_context().run, self.wywolaj, *args) for args in argumenty]
            return [z.result() for z in zadania]

    def api(self):
        return {'model_profilu': self.profil, 'model': self.wywolaj, 'modele': self.fala}


class Kompilacja:
    def __init__(self, sk, model, *, limit_szkicow=LIMIT_SZKICOW, limit_notatek=LIMIT_NOTATEK, na_sucho=False, rownolegle=None):
        self.sk, self.model = sk, model
        self._args = dict(limit_szkicow=limit_szkicow, limit_notatek=limit_notatek, na_sucho=na_sucho,
                          rownolegle=ROWNOLEGLE if rownolegle is None else rownolegle, model=model is not None)

    def _metoda(self, nazwa, **args):
        return wiedza({}, 'kompilacja.' + nazwa, skarbiec=self.sk.root, stan=self.sk.stan, **args)

    def orzeczenia(self, szkic):
        return self._metoda('orzeczenia', szkic=szkic)

    def szkice(self):
        return list(map(Path, self._metoda('szkice')))

    def sprzatnij_zrobione(self):
        return self._metoda('sprzatnij_zrobione')

    def cel_kompilacji(self, rel):
        return self._metoda('cel_kompilacji', rel=rel)

    def wlasny_format(self, rel):
        return self._metoda('wlasny_format', rel=rel)

    def bliska_notatka(self, sciezka):
        return self._metoda('bliska_notatka', sciezka=sciezka)

    def uruchom(self):
        return wiedza(_Hermes(self.model).api(), 'kompiluj', skarbiec=self.sk.root, stan=self.sk.stan, args=self._args)


def main(argv=None):
    _lib().utf8_wyjscie()
    return wiedza(_Hermes().api(), 'kompilacja.main', argv=sys.argv[1:] if argv is None else argv,
                  prog=Path(sys.argv[0]).name)


if __name__ == '__main__':
    sys.exit(main())
