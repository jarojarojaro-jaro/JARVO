#!/usr/bin/env python3
"""Darmowy audyt mobilny firmy: aplikacje w App Store i Google Play, linki strona → aplikacja, PWA i wymogi widoczne
publicznie. Re-eksport z modułu natywnego jarvo_rdzen; logika: rust/jarvo-narzedzia/src/profiles_audyt_mobilny.rs,
wiązanie z Pythonem: rust/jarvo-py/src/profiles_audyt_mobilny.rs, budowa modułu: rust/README.md.
"""
import os as _os, sys as _sys
from pathlib import Path as _Path
_tu = _Path(__file__).resolve()
_app = _os.environ.get("JARVO_REPO")
if _tu.parts[-4:] == ('profiles', 'jarvo-mobile', 'scripts', 'audyt_mobilny.py') and (_tu.parents[3] / "jarvo" / "__init__.py").is_file():
    _app = str(_tu.parents[3])
if _app and _app not in _sys.path:
    _sys.path.append(_app)

_sys.path.insert(0, str(_tu.parent))
import mobile_lib as ml  # noqa: E402,F401
from mobile_lib import Kontrola  # noqa: E402,F401

from jarvo.jarvo_rdzen.profiles_audyt_mobilny import (  # noqa: E402,F401
    ANDROID_APP, FORMY_PRAWNE, IOS_LINK, KONKRETY, KRAJ, KTO_NAZWA, MALO_LINKOW, OGOLNIKI, PLAY_LINK, PL_SLOWA,
    PRYWATNOSC, TEMATY_SKARG, TYPOWE_PRYWATNOSC, USUWANIE, aasa, aasa_ids as _aasa_ids, android_strona, assetlinks,
    audyt, czytaj_manifest, czytaj_strone, ios_lookup, ios_opinie, ios_strona, ios_szukaj, kontrole_android,
    kontrole_ios, kontrole_linkow, kontrole_strony, main, najlepszy, nasza, popr_oceny as _popr_oceny, raport_md,
    szukaj_prywatnosci,
)

if __name__ == "__main__":
    _sys.exit(main())
