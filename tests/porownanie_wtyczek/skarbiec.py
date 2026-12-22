"""Identyczne wejście, pomiar zapytań i kontrola zapisów dostawcy pamięci. Tylko sztuczne dane."""
import argparse
import json
import os
import re
import resource
import statistics
import sys
import time
from itertools import chain
from pathlib import Path


TEMATY = (
    ('kolej', 'bilet', 'pociąg', 'peron'), ('ogród', 'nasiona', 'grządka', 'rozsada'),
    ('muzyka', 'gitara', 'próba', 'scena'), ('zegar', 'wskazówka', 'wahadło', 'mechanizm'),
    ('piekarnia', 'chleb', 'mąka', 'zakwas'), ('szkoła', 'lekcja', 'tablica', 'dziennik'),
    ('żegluga', 'statek', 'port', 'nabrzeże'), ('poczta', 'list', 'paczka', 'przesyłka'),
)


def przygotuj(katalog):
    pytania = []
    for i, (temat, *slowa) in enumerate(TEMATY):
        for j, slowo in enumerate(slowa):
            rel = f'pojecia/{temat} {slowo}'
            plik = katalog / (rel + '.md')
            plik.parent.mkdir(exist_ok=True, parents=True)
            kod = f'klasa{i}stan{j}'
            tekst = (f'---\ntyp: pojecie\ntagi: [{temat}]\nstatus: aktualna\nzmieniono: 2026-09-30\n'
                     f'zrodlo: próba\n---\n# {temat.title()}: {slowo}\n\n**{slowo.title()} należy do grupy {kod}.**\n\n'
                     f'Zobacz [[pojecia/{temat} {slowa[(j+1) % len(slowa)]}]].\n')
            plik.write_bytes(tekst.encode())
            pytania += [(f'Gdzie opisano {slowo} w dziale {temat}?', rel), (f'Co oznacza {kod}?', rel)]
    return pytania


def pomiar(profil, zapytania):
    czasy, wyniki = [], []
    for q, wzor in zapytania:
        start = time.perf_counter_ns()
        blok = profil.prefetch(q)
        czasy.append(time.perf_counter_ns() - start)
        tresc = profil.handle_tool_call('wiedza_szukaj', {'zapytanie': q, 'limit': 5})
        wyszukane = [r['sciezka'] for r in json.loads(tresc)['wyniki']]
        przypomniane = re.findall(r'^- `([^`]+)`', blok, flags=re.MULTILINE)
        wyniki.append((q, wzor, tresc, blok, wyszukane, przypomniane))
    for rodzaj, kol in (('szukanie', 4), ('przypomnienia', 5)):
        pozycje = [r[kol].index(r[1]) + 1 if r[1] in r[kol] else 0 for r in wyniki]
        if not any(pozycje):
            raise AssertionError(f'Brak trafień: {rodzaj}')
        print(rodzaj, sum(bool(p) for p in pozycje), '/', len(pozycje), 'MRR',
              round(statistics.mean(1/p if p else 0 for p in pozycje), 4))
    print('prefetch mediana µs', statistics.median(czasy) / 1000, 'p95 µs', sorted(czasy)[int(.95*len(czasy))] / 1000,
          'RSS KiB', resource.getrusage(resource.RUSAGE_SELF).ru_maxrss)
    return wyniki


def odtworz(profil, nagranie):
    # Te same wywołania na kontrolnym profilu Web. Nie uruchamia narzędzi
    # zewnętrznych. Pierwotne profile i prawa sprawdzają oba przebiegi pytest.
    wyniki = []
    with nagranie.open(encoding='ascii') as f:
        for linia in f:
            test, nazwa, args, kw = json.loads(linia)
            wyniki.append([test, nazwa, getattr(profil, nazwa)(*args, **kw)])
    if not wyniki:
        raise ValueError('Puste nagranie wiedzy')
    return wyniki


def uruchom(repo, baza, raport, nagranie):
    baza.mkdir()
    home = baza / 'profiles/jarvo-web'
    home.mkdir(parents=True)
    sk = baza / 'jarvo/knowledge'
    os.environ.update(HERMES_HOME=str(home), JARVO_KNOWLEDGE_DIR=str(sk), JARVO_STATE_DIR=str(baza / 'jarvo/state'),
                      WIEDZA_DZIS='2026-09-30')
    sys.path[:0] = [str(repo), str(repo / 'tests')]
    from test_wiedza_plugin import pl
    pytania = przygotuj(sk)
    profil = pl.SkarbiecProvider()
    profil.initialize('sesja-porownania', hermes_home=str(home), platform='api_server', agent_context='primary')
    try:
        wyniki = pomiar(profil, pytania)
        zapisy = []
        for i, (temat, *slowa) in enumerate(TEMATY):
            args = {'typ': 'fakt', 'tytul': f'Żółć {i}: {temat}', 'tresc': f'Łączę {slowa[0]} z {slowa[1]}.\nE\u0301.',
                    'zrodlo': 'rozmowa próbna', 'tagi': [temat, slowa[0]]}
            wynik = profil.handle_tool_call('wiedza_zapisz', args)
            rel = json.loads(wynik)['szkic']
            assert (sk / (rel + '.md')).is_file()
            zapisy.append(wynik)
        odtworzone = odtworz(profil, nagranie) if nagranie else []
        print('Nagranie wiedzy:', len(odtworzone))
        with raport.open('w', encoding='ascii') as f:
            for w in chain(wyniki, zapisy, odtworzone):
                print(json.dumps(w, ensure_ascii=True), file=f)
    finally:
        profil.shutdown()


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    for nazwa in ('repo', 'baza', 'raport'):
        parser.add_argument(nazwa, type=Path)
    parser.add_argument('--nagranie', type=Path)
    a = parser.parse_args()
    uruchom(a.repo.resolve(), a.baza.resolve(), a.raport, a.nagranie)
