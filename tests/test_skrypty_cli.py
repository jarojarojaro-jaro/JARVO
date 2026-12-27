"""Dane na wejściu i odpowiedź JSON z binarki testowej, bez instalacji w PATH."""
import json

from skrypty_cli import skrypt


def test_winner_clear():
    dane = {"metryka": "hook", "dni": 5, "warianty": [
        {"nazwa": "A", "obejrzenia3s": 250, "wyswietlenia": 1500},
        {"nazwa": "B", "obejrzenia3s": 480, "wyswietlenia": 1500}]}
    r = json.loads(skrypt("eksperyment", "--json", stdin=json.dumps(dane)))
    assert r["stan"] == "zwyciezca" and r["lider"] == "B" and "A" in r["do_wylaczenia"]
