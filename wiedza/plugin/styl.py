"""Styk reguł stylu używany przez profil lekki Hermesa."""
import os
import sys
from pathlib import Path

_app = os.environ.get('JARVO_REPO') or str(Path(__file__).resolve().parents[2])
if _app not in sys.path:
    sys.path.append(_app)
from jarvo.wtyczki import wiedza


def bez_myslnikow(tekst):
    return wiedza({}, 'styl.bez_myslnikow', tekst=tekst)


def bez_karty(tekst):
    return wiedza({}, 'styl.bez_karty', tekst=tekst)


def powitanie_bez_imienia(tekst, imie):
    return wiedza({}, 'styl.powitanie_bez_imienia', tekst=tekst, imie=imie)
