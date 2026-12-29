"""Krótkie dopytania, źródła i potwierdzanie zapisu w granicach jednej tury."""
from __future__ import annotations

import contextlib
import datetime as dt
import json
import re
import sqlite3
import threading

_DROBNE = frozenset('ok okay okej oki tak nie dzieki dziekuje bardzo wielkie swietnie super dobra dobrze hej czesc '
                    'thx thanks thank you very much yes yep yeah cool great perfect hello hi sure'.split())
_NAWIAZANIE = re.compile(r'\b(?:to|tamto|tego|nadal|dalej|znowu|wczesniej|powyz(?:ej|sze)|tamten|ponownie|'
                          r'it|this|that|them|these|those|again|same|above|still|previous|earlier)\b')
_POUFNE = re.compile(r'\b(?:has[łl]o|password|passwd|passphrase|pin|token|secret|klucz api|api[ _-]?key|'
                     r'authorization|bearer|login|username|nazwa użytkownika)\b'
                     r'(?:[ \t]+(?:(?:dla|do|for|on|w)\s+[^\s:=]+|\([^()\n]{1,40}\)|(?!(?:the|this|that|a|an)\b)[\w.-]+)){0,2}?'
                     r'(?:[ \t]*[:=]|[ \t]+(?:to|is|jest)\s+(?!(?:w sejfie|in the vault|required|necessary|optional)\b)\S+|'
                     r'[ \t]+(?:\S*[@!#$%^&*]\S*|\S*\d\S*))', re.I)
_NUMER = re.compile(r'(?<![\w/])\d+(?:[ -]\d+)*\b')
PYTANIE_O_CYTAT = re.compile(r'\b(?:(?:co|kiedy) (?:dokładnie |dokladnie )?(?:m[oó]wi|pisa|powiedzia)[łl][ea]m|'
                             r'dosłownie|cytuj|cytat|(?:when|what) (?:exactly )?did i (?:say|write)|verbatim|exact words|quote me)\b', re.I)


def poufne(lib, tekst):
    if lib.zawiera_sekret(tekst):
        return True
    for m in _POUFNE.finditer(tekst):
        if re.match(r'login to (?:the )?[\w.-]+\s+(?:takes|requires|is|was|fails)\b|'
                    r'token (?:kosztuje|costs|price)\s+[\d.,]+\s+(?:usd|eur|pln)\b', tekst[m.start():], re.I):
            continue
        return True
    for m in _NUMER.finditer(tekst):
        if re.search(r'\b(?:IMEI|EAN)\s*[:=]?\s*$', tekst[max(0, m.start()-15):m.start()], re.I):
            continue
        if not 13 <= len(m[0]) <= 37:
            continue
        cyfry = [int(c) for c in reversed(m[0]) if c.isdigit()]
        if 13 <= len(cyfry) <= 19 and sum(c if i % 2 == 0 else (c * 2 - 9 if c > 4 else c * 2) for i, c in enumerate(cyfry)) % 10 == 0:
            return True
    return False


def zapytanie(lib, tekst, poprzednie=()):
    """Historia tylko tego samego rozmówcy, od najnowszej. Nigdy nie dokładaj odpowiedzi modelu."""
    if not tekst or tekst.lstrip().startswith('/') or poufne(lib, tekst):
        return ''
    q = lib.bez_ogonkow(tekst.lower())
    if set(re.findall(r'\w+', q)) <= _DROBNE:
        return ''
    if len(q) > 90 or not _NAWIAZANIE.search(q):
        return tekst
    kontekst = []
    for wpis in poprzednie:
        if not wpis or wpis == tekst or poufne(lib, wpis) or wpis.lstrip().startswith(('/', '[')):
            continue
        if set(re.findall(r'\w+', lib.bez_ogonkow(wpis.lower()))) <= _DROBNE:
            continue
        bez_adresow = re.sub(r'https?://\S+', '', wpis, flags=re.I)
        slowa = [s for s in re.findall(r'\w+', bez_adresow) if len(s) > 2 and s.lower() not in lib.STOPSLOWA]
        if slowa:
            kontekst.extend(slowa[:8])
        if len(kontekst) >= 8:
            break
    return ' '.join((tekst, *kontekst))


def cytaty(stan, agent, pytanie, lib, tematy, wlasne, *, brak_notatek=False, omp=False, powrot=''):
    """Wyłącznie oryginalne wypowiedzi właściciela z aktywnego wątku uprawnionego rozmówcy."""
    jawne = PYTANIE_O_CYTAT.search(pytanie)
    if not stan or not agent or not (jawne or brak_notatek or powrot) or poufne(lib, pytanie):
        return []
    klucze = tematy.rdzenie(lib, PYTANIE_O_CYTAT.sub('', pytanie))
    baza = stan / 'rozmowy.db'
    if not klucze or not baza.is_file():
        return []
    slowa = sorted(klucze, key=lambda x: (-len(x), x))[:8]
    filtr = ' OR '.join('instr(e.szukaj, ?) > 0' for _ in slowa)
    odbiorca = "w.zaplecze='hermes' AND p.agent=?"
    if omp:
        odbiorca = "((w.zaplecze='omp' AND w.rozmowca=?) OR (w.zaplecze='hermes' AND p.agent='jarvo' AND w.rozmowca='f:jarvo'))"
    sql = ("SELECT DISTINCT e.tekst, e.dane, e.utworzony_at, e.id FROM przebiegi p JOIN wpisy e ON e.id=p.wpis_id "
           "JOIN watki w ON e.watek_id=w.id WHERE e.rodzaj='wlasciciel' AND w.rodzaj!='test' AND w.czat=0 "
           "AND w.usuniety_at IS NULL AND substr(w.id,1,3)!='wp_' AND p.zrodlo='wlasciciel' "
           "AND substr(coalesce(p.sesja_id,''),1,9)!='jarvo_wp_' AND " + odbiorca +
           f" AND ({filtr}) ORDER BY e.utworzony_at DESC LIMIT 100")
    wyniki = []
    try:
        with contextlib.closing(sqlite3.connect(baza.absolute().as_uri()+'?mode=ro', uri=True, timeout=0.1)) as db:
            for tekst, dane, ts, wpis in db.execute(sql, (agent, *slowa)):
                try:
                    dane = json.loads(dane)
                    data = dt.datetime.fromtimestamp(ts).strftime('%Y-%m-%d %H:%M')
                except (TypeError, ValueError, OSError, OverflowError):
                    continue
                if not isinstance(dane, dict) or dane.get('czat') or dane.get('cytaty') and 'wlasne' not in dane:
                    continue
                s = wlasne(str(dane.get('wlasne', tekst) or ''))
                if not s or poufne(lib, s) or PYTANIE_O_CYTAT.search(s) or pytanie.strip().startswith(s.strip()) or s.strip() == powrot:
                    continue
                kandydat = None
                for zdanie in re.split(r'(?<=[.!?])\s+|\n+', s):
                    if not zdanie or len(zdanie) > 500 or (not jawne and not powrot and zdanie.endswith('?')):
                        continue
                    trafienia = len(klucze & tematy.rdzenie(lib, zdanie))
                    if trafienia >= (1 if jawne else min(2, len(klucze))) and (not kandydat or kandydat[0] < trafienia):
                        kandydat = (trafienia, {'data': data, 'cytat_wlasciciela': zdanie, 'wpis': wpis})
                if kandydat:
                    wyniki.append(kandydat)
                    if not jawne:
                        break
    except sqlite3.Error:
        return []
    wyniki.sort(key=lambda r: -r[0])  # przy takim samym pokryciu wygrywa nowsza wypowiedź
    return [w for _, w in wyniki[:3]]


def zrodla(ix, lib, tematy, pytanie):
    """Drugi krok tylko w indeksie własnego skarbca. Źródło nie nadaje rangi decyzji."""
    slowa = tematy.rdzenie(lib, pytanie)
    if not slowa:
        return []
    materialy = ('zrodla/rozmowy/', 'zrodla/karty/', 'zrodla/pliki/')
    wyniki = ix.szukaj(pytanie, limit=8, zakres=materialy, zrodla=True, silnik='slowa')
    odpowiedzi = []
    for w in wyniki:
        rel = w['sciezka']
        if not rel.startswith(materialy) or w.get('status') in lib.NIEPOTWIERDZONE:
            continue
        try:
            n = ix.sk.wczytaj(rel)
        except (ValueError, OSError):
            continue
        if n.sciezka != rel or n.fm.get('marka') or n.fm.get('proba') or 'jarvo_wp_' in str(n.fm.get('zrodlo', '')):
            continue
        linie = (x.strip() for x in n.tresc.splitlines() if x.strip() and not x.startswith(('#', '<!--')))
        linia = max(linie, key=lambda x: len(slowa & tematy.rdzenie(lib, x)), default='')
        if not slowa.intersection(tematy.rdzenie(lib, linia)) or poufne(lib, linia):
            continue
        odpowiedzi.append({'sciezka': rel, 'fragment': linia[:480], 'data': tematy.opis(lib, n, pytanie)[0]})
        if len(odpowiedzi) == 3:
            break
    return odpowiedzi


# Hermes wywołuje transform_tool_result i transform_llm_output z tymi samymi identyfikatorami.
_ZAPIS = re.compile(r'^(?:(?:jasne|dobrze|oczywiście|ok|okej|gotowe|tak|przyj[ąe][łl][ea]m|już|sure|of course|done|got it)[,!:.\s]+)?'
                    r'(?:zapisa(?:[łl][ea]m|ne|no)|zapamięta(?:[łl][ea]m|ne|no)|doda[łl][ea]m do pamięci|'
                    r'(?P<en>(?:i(?:[’\']ve| have)? )?(?:saved|memorized|remembered|stored|recorded)))\b', re.I)
_PAMIEC = re.compile(r'\b(?:w pamięci|do pamięci|w skarbcu|w notatkach|decyzj\w*|ustaleni\w*|zasad\w*|'
                     r'memory|vault|notes|rule|decision|preference)\b', re.I)
_ZAMEK = threading.Lock()
_POTWIERDZONE = {}
_PYTANIA = {}
_PRZYPOMNIJ = re.compile(r'^(?:(?:czy )?pamiętasz|czy pamietasz|co (?:o .{1,100} )?pamiętasz|co ustaliliśmy|'
                         r'do you remember|what (?:do you remember|did we decide))\b', re.I)


def poczatek(sesja, tura, tekst):
    if not sesja:
        return
    if not tura:
        with _ZAMEK:
            _POTWIERDZONE.pop((sesja, ''), None)
            _PYTANIA.pop((sesja, ''), None)
    pytanie = _PRZYPOMNIJ.match(tekst) or PYTANIE_O_CYTAT.match(tekst)
    if not pytanie or re.search(r'\?\s*\S|\b(?:sprawdź|sprawdz|pobierz|napisz|wyślij|wyszukaj w sieci|search online|check|fetch|look up|write|send)\b', tekst[pytanie.end():], re.I):
        return
    with _ZAMEK:
        if len(_PYTANIA) >= 512:
            _PYTANIA.pop(next(iter(_PYTANIA)))
        _PYTANIA.setdefault((sesja, tura or ''), set())


def limit(sesja, tura, narzedzie):
    with _ZAMEK:
        uzyte = _PYTANIA.get((sesja, tura))
        if uzyte is None:
            return None
        if narzedzie in ('wiedza_szukaj', 'wiedza_czytaj') and narzedzie not in uzyte:
            uzyte.add(narzedzie)
            return None
        return {'action': 'block', 'message': 'Pytanie o pamięć: jedno szukanie i jeden odczyt. Wskaż źródło albo powiedz, że nie wiesz. '
                'Recall question: one search and one read. Cite your source or say you do not know.'}


def odnotuj(sesja, tura, narzedzie, wynik):
    if not sesja or narzedzie not in ('wiedza_zapisz', 'wiedza_orzeczenie', 'memory'):
        return
    try:
        dane = json.loads(wynik)
    except (TypeError, ValueError):
        return
    if not isinstance(dane, dict) or dane.get('error') or dane.get('success') is False:
        return
    if (narzedzie == 'memory' and dane.get('success') is True or narzedzie == 'wiedza_zapisz' and (dane.get('szkic') or dane.get('temat'))
            or narzedzie == 'wiedza_orzeczenie' and dane.get('orzeczenie')):
        with _ZAMEK:
            if len(_POTWIERDZONE) >= 512:
                _POTWIERDZONE.pop(next(iter(_POTWIERDZONE)))
            _POTWIERDZONE[sesja, tura or ''] = True


def sprawdz_zapis(tekst, sesja, tura):
    with _ZAMEK:
        _PYTANIA.pop((sesja, tura or ''), None)
        if _POTWIERDZONE.pop((sesja, tura or ''), False):
            return tekst
    if not isinstance(tekst, str):
        return tekst
    for zdanie in re.split(r'(?<=[.!?])\s+|\n+', tekst.strip()):
        fraza = zdanie.lstrip(' *•-')
        m = _ZAPIS.match(fraza)
        if not m or not (_PAMIEC.search(fraza) or fraza[m.end():].strip(' *.!').lower() in {'', 'to', 'it', 'this', 'that'}):
            continue
        poprawka = ('Correction: I cannot confirm that this was saved to memory.' if m['en']
                    else 'Sprostowanie: nie mam potwierdzenia zapisu w pamięci.')
        tekst = tekst.replace(zdanie, poprawka)
    return tekst
