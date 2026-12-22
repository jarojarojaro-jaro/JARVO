#!/usr/bin/env python3
"""Cienki styk espeak-ng/phonemizer dla natywnego jarvo_rdzen::infra_jarvo_tts_matcha.

Trzy proby przeniesienia fonemizera bez Pythona sa w raporcie badania/rust/skrypty/mowa-1.md
i `zespol notka 354`. Tutaj nie ma logiki normalizacji, skrotow ani symboli: tylko EspeakBackend
z espeakng_loader (ten sam co w infra/bin/jarvo_tts_matcha.py) i wymiana JSON Lines z Rustem:

    {"jezyk": "pl", "tekst": "..."}  ->  {"ipa": "..."} albo {"blad": "..."}
"""

from __future__ import annotations

import json
import sys

_BACKENDY: dict = {}


def _backend(jezyk: str):
    """EspeakBackend (phonemizer) na bibliotece espeak-ng z espeakng-loader; jeden na język, tworzony raz."""
    if jezyk not in _BACKENDY:
        import espeakng_loader  # type: ignore
        from phonemizer.backend import EspeakBackend  # type: ignore
        from phonemizer.backend.espeak.wrapper import EspeakWrapper  # type: ignore

        EspeakWrapper.set_library(espeakng_loader.get_library_path())
        EspeakWrapper.set_data_path(espeakng_loader.get_data_path())
        _BACKENDY[jezyk] = EspeakBackend(
            language=jezyk,
            preserve_punctuation=True,
            with_stress=True,
            words_mismatch="ignore",
            language_switch="remove-flags",
        )
    return _BACKENDY[jezyk]


def _fon(jezyk: str, tekst: str) -> str:
    return _backend(jezyk).phonemize([tekst], strip=True, njobs=1)[0]


def main() -> int:
    for linia in sys.stdin:
        linia = linia.strip()
        if not linia:
            continue
        try:
            dane = json.loads(linia)
            jezyk = dane["jezyk"]
            tekst = dane["tekst"]
            if not isinstance(jezyk, str) or not isinstance(tekst, str):
                raise TypeError("jezyk i tekst musza byc napisami")
            wynik = {"ipa": _fon(jezyk, tekst)}
        except Exception as e:  # noqa: BLE001
            wynik = {"blad": f"{type(e).__name__}: {e}"}
        sys.stdout.write(json.dumps(wynik, ensure_ascii=False) + "\n")
        sys.stdout.flush()
    return 0


if __name__ == "__main__":
    sys.exit(main())
