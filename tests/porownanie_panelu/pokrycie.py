"""Tabela pokrycia tras HQ i wiedzy w próbie HTTP: sukces z treścią, odmowa i skutek na dysku."""
from __future__ import annotations

import re
from collections import Counter
from pathlib import Path
from urllib.parse import urlsplit

PREFIX_HQ = '/api/plugins/jarvo-hq'
PREFIX_WIEDZA = '/api/plugins/jarvo-wiedza'
PLIKI_HQ = ('plugin_api.py', 'raporty.py', 'os_floty.py', 'klucze_omp.py', 'limity.py', 'mozg_zrodla.py',
            'podglad_zywo.py')
PLIKI_DYN = ('aplikacje_agentow.py', 'komendy.py', 'trasy_aplikacji.py', 'trasy_rozmow.py')


def _wzory(tekst: str, plik: str) -> list[tuple[str, str]]:
    wynik = []
    for m in re.finditer(r'@router\.(get|post|put|patch|delete|api_route|websocket)\(\s*"([^"]+)"([^)]*)\)', tekst):
        metoda, sciezka, reszta = m.groups()
        if metoda == 'api_route':
            mm = re.search(r'methods=\[([^\]]*)\]', reszta)
            if mm:
                for x in re.findall(r'"(\w+)"', mm.group(1)):
                    wynik.append((x.upper(), sciezka))
        elif metoda == 'websocket':
            wynik.append(('WS', sciezka))
        else:
            wynik.append((metoda.upper(), sciezka))
    for m in re.finditer(r'router\.api_route\(\s*"([^"]+)",\s*methods=\[([^\]]*)\]', tekst):
        sciezka, mm = m.groups()
        for x in re.findall(r'"(\w+)"', mm):
            wynik.append((x.upper(), sciezka))
    for m in re.finditer(r'@trasa\("(\w+)",\s*"([^"]+)"', tekst):
        wynik.append((m.group(1).upper(), m.group(2)))
    return wynik


def trasy(archiwum: Path) -> list[tuple[str, str, str]]:
    """(prefiks, metoda, wzorzec ścieżki) z kodu wyroczni."""
    wynik = []
    for plik in PLIKI_HQ + PLIKI_DYN:
        p = archiwum / 'hq/plugin' / plik
        if p.is_file():
            for metoda, sciezka in _wzory(p.read_text(), plik):
                wynik.append((PREFIX_HQ, metoda, sciezka))
    p = archiwum / 'wiedza/plugin/dashboard/plugin_api.py'
    if p.is_file():
        for metoda, sciezka in _wzory(p.read_text(), 'wiedza/plugin_api.py'):
            wynik.append((PREFIX_WIEDZA, metoda, sciezka))
    widziane = set()
    out = []
    for prefiks, metoda, sciezka in wynik:
        klucz = (prefiks, metoda, sciezka)
        if klucz not in widziane:
            widziane.add(klucz)
            out.append(klucz)
    return out


def _regex(sciezka: str) -> re.Pattern:
    czesci = []
    for kawalek in re.split(r'(\{[^}]+\})', sciezka):
        if kawalek.startswith('{') and kawalek.endswith('}'):
            if ':path' in kawalek:
                czesci.append('.*')
            else:
                czesci.append('[^/]+')
        else:
            czesci.append(re.escape(kawalek))
    return re.compile('^' + ''.join(czesci) + '$')


def _klasyfikuj(wzory, metoda: str, surowa: str):
    sciezka = urlsplit(surowa).path
    kandydaci = []
    for prefiks, m, wzor in wzory:
        if m != metoda:
            continue
        pelna = prefiks + wzor
        if _regex(pelna).match(sciezka):
            statyczne = len([x for x in wzor.split('/') if x and not x.startswith('{')])
            kandydaci.append((statyczne, len(wzor), prefiks, wzor))
    if not kandydaci:
        return None
    kandydaci.sort(reverse=True)
    _, _, prefiks, wzor = kandydaci[0]
    return prefiks, metoda, wzor


def raport(archiwum: Path, wyniki, skutki, plik: Path | None = None) -> None:
    wzory = trasy(archiwum)
    liczniki = {w: {'all': 0, 'ok': 0, 'ok_body': 0, 'odmowa': 0, 'blad': 0, 'skutek': 0, 'statusy': Counter()}
                for w in wzory}
    znane = {(prefiks, metoda, wzor) for prefiks, metoda, wzor in wzory}
    nieznane = Counter()
    skutki_po_trasie = Counter()
    for req, odp in wyniki:
        if req is None:
            continue
        klucz = _klasyfikuj(wzory, req.method, req.url.raw_path.decode('latin1'))
        if klucz is None:
            nieznane[(req.method, urlsplit(req.url.raw_path.decode('latin1')).path)] += 1
            continue
        status = odp[0]
        cialo = odp[2] if len(odp) > 2 else b''
        d = liczniki[klucz]
        d['all'] += 1
        d['statusy'][status] += 1
        if 200 <= status < 300:
            if cialo:
                d['ok_body'] += 1
            else:
                d['ok'] += 1
        elif 400 <= status < 500:
            d['odmowa'] += 1
        elif status >= 500:
            d['blad'] += 1
    for metoda, surowa, zmienione in skutki:
        klucz = _klasyfikuj(wzory, metoda, surowa.decode('latin1') if isinstance(surowa, bytes) else surowa)
        if klucz is not None and zmienione:
            skutki_po_trasie[klucz] += 1
    for klucz, n in skutki_po_trasie.items():
        if klucz in liczniki:
            liczniki[klucz]['skutek'] = n
    linie = []
    for prefiks, metoda, wzor in sorted(wzory, key=lambda x: (x[0], x[2], x[1])):
        d = liczniki[(prefiks, metoda, wzor)]
        nazwa = ('HQ' if prefiks == PREFIX_HQ else 'WIEDZA') + ' ' + metoda + ' ' + wzor
        statusy = ' '.join(f'{k}:{v}' for k, v in sorted(d['statusy'].items()))
        linie.append(f'{nazwa:60} all={d["all"]:3} ok_body={d["ok_body"]:3} ok_puste={d["ok"]:2} '
                     f'odmowa={d["odmowa"]:3} blad={d["blad"]:2} skutek={d["skutek"]:2} [{statusy}]')
    print('POKRYCIE TRAS:')
    for linia in linie:
        print(linia)
    if nieznane:
        print('NIEZNANE:', ', '.join(f'{m} {p} x{n}' for (m, p), n in sorted(nieznane.items())))
    if plik is not None:
        plik.write_text('\n'.join(linie) + '\n', encoding='utf-8')
