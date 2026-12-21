"""Korpus kontrolny z kodu Hermesa o wersji wskazanej w vendor/natywne.yaml, bez danych użytkownika."""
import importlib.util
import json
import random
import string
import sys
from pathlib import Path


def przypadki():
    rng = random.Random(211221)
    wzory = ['Zwykły tekst: {}', 'Authorization: Bearer {}', 'X-Api-Key: {}', 'API_KEY={}',
             'https://example.test/?token={}', 'dołączony tekst: {}', '{"password":"%s"}',
             'https://test:{}@example.test/', '  {}  ', 'plik: {}', 'Wynik: {}\nPonów', 'Łódź e\u0301 {}']
    for i in range(160):
        tekst = ''.join(rng.choices(string.ascii_letters + string.digits, k=rng.randrange(1, 70)))
        wzor = rng.choice(wzory)
        wartosc = wzor % tekst if '%s' in wzor else wzor.format(tekst)
        yield 'utajnij', wartosc
        yield 'utajnij_krok', wartosc
        nazwa = rng.choice(['plik.txt', 'wyniki', '.env', 'auth.json', 'state.db', 'test.token', 'klucz.pub', 'a.env'])
        rodzic = rng.choice(['praca', 'zażółć', 'e\u0301', '.ssh', '.secrets', '.config/gh', 'puste', 'folder a'])
        sep = rng.choice(['/', '\\'])
        yield 'poufny_krok', sep.join(['', tekst, rodzic, nazwa])
    for _ in range(80):
        wiersze = []
        for i in range(rng.randrange(1, 9)):
            rola = rng.choice(['user', 'assistant', 'tool'])
            tekst = rng.choice(['Zwykła odpowiedź', 'Zażółć', 'A\u0301', 'Hello\n\nworld', '',
                                '[System: notice]', '[CONTEXT SUMMARY]: zwięźle', 'Jutro?'])
            wiersze.append({'role': rola, 'content': tekst, 'id': i + 1, 'timestamp': float(i)})
        yield 'projektuj', wiersze


def generuj(archiwum, hermes, wyjscie):
    sys.path.insert(0, str(hermes))
    from hermes_cli.web_routers.sessions import _project_for_display
    from agent.redact import redact_sensitive_text
    spec = importlib.util.spec_from_file_location('ochrona', archiwum / 'hq/plugin/ochrona.py')
    ochrona = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(ochrona)
    assert ochrona._HERMES_REDAKCJA is redact_sensitive_text
    with wyjscie.open('x') as plik:
        for typ, dane in przypadki():
            fn = _project_for_display if typ == 'projektuj' else getattr(ochrona, typ)
            wejscie = json.dumps(dane, ensure_ascii=False)
            wynik = fn(dane)
            print(json.dumps({'typ': typ, 'dane': json.loads(wejscie), 'oczekiwane': wynik}, ensure_ascii=False), file=plik)


if __name__ == '__main__':
    generuj(*(Path(s).resolve() for s in sys.argv[1:]))
