"""Polski normalizator tekstu lektora (rust/jarvo-narzedzia-inne/src/infra_jarvo_tts_pl.rs)."""
import os
import sys
from pathlib import Path

_app = os.environ.get("JARVO_REPO") or str(Path(__file__).resolve().parents[2])
if _app not in sys.path:
    sys.path.append(_app)
from jarvo.wtyczki import mowa  # noqa: E402


def normalizuj(tekst: str) -> str:
    return mowa("normalizuj", tekst=tekst)
