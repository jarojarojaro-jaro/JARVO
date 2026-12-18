"""na-czystej --ref main tests/live/klik_panelu.py --bramka

Aktywny obchód wyłącznie na pustej instalacji próbnej. Wyniki i zrzuty trafiają do OBCHOD_OUT.
Nie wymaga importów z repo: na-czystej przenosi na maszynę tylko ten plik.
"""
import argparse
import json
import math
import os
import re
import statistics
import subprocess
import time
from pathlib import Path
from urllib.parse import quote, urlsplit



SEKCJE = "rozmowcy model uzycie powiadomienia dostep wyglad jezyk zespol eksport system".split()
ROZMOWA = "#/o/f:jarvo"
POLE = "[data-kompozytor]"
ODWROC = {'thq-ed-pill': '.thq-ed-top .thq-ed-pill.is-on',
          'thq-ed-btn.thq-ed-caret': '.thq-ed-caret[aria-expanded=true]',
          'j-r-zwin': '.j-r-rozwin', 'j-inne': 'button.j-inne'}
# Nasłuch przed startem Preacta obejmuje również elementy bez roli i bez atrybutu onclick.
START = r"""
(() => {
  const kliki = new WeakSet(), dodaj = EventTarget.prototype.addEventListener;
  EventTarget.prototype.addEventListener = function(typ, ...args) {
    if (typ === 'click') kliki.add(this);
    return dodaj.call(this, typ, ...args);
  };
  const selektor = 'button,a,input,textarea,select,summary,[contenteditable=true],' +
    '[role=button],[role=tab],[role=option],[role=menuitem],[role=switch],[role=checkbox],[role=radio]';
  const widac = e => e.checkVisibility({opacityProperty:true,visibilityProperty:true}) &&
    !e.closest('[inert],.j-sr') && e.getClientRects().length;
  function lista() {
    const n = new Map(), wynik = [];
    const okno = document.querySelector('.thq-ed') || document.querySelector('.j-wys,.j-menu,.j-lista-ag,.j-okno') ||
      (innerWidth < 1024 && document.querySelector('.j-uklad.is-wysuniety .j-pasek'));
    for (const e of (okno || document.body).querySelectorAll('*')) {
      if (!okno && self===top && !e.closest('.jarvo-app')) continue;
      if (!(e.matches(selektor) || e.onclick || kliki.has(e)) || !widac(e)) continue;
      const r = e.getBoundingClientRect();
      if (!r.width || !r.height) continue;
      const typ = e.localName, klasa = [...e.classList].filter(x => !x.startsWith('is-')).join('.');
      const tor = e.matches('.thq-ed-track') ? [...e.classList].find(x => x.startsWith('is-')) : null;
      const nazwa = (e.ariaLabel || e.title || e.placeholder || (tor && `Tło toru: ${tor}`) || e.innerText || e.getAttribute('role') || typ)
        .trim().replace(/\s+/g,' ').slice(0,90);
      const staly = e.closest('[data-podpowiedz]')?.dataset.podpowiedz ||
        (e.matches('.j-mozg-wstecz,.j-pig-tryb,.j-pig-k,.j-pig-l') ? klasa : null);
      const klucz = [typ,klasa,staly || e.getAttribute('href') || e.getAttribute('data-sekcja') || e.dataset.agent || nazwa].join(':');
      const nr = n.get(klucz) || 0;
      n.set(klucz,nr+1);
      wynik.push({e,id:klucz+'#'+nr,typ,klasa,nazwa,w:r.width,h:r.height,
        przycisk:e.matches('button,summary,[role=button],[role=tab],[role=menuitem],[role=switch]'),
        eksport:!!e.closest('.thq-ed-split') && !e.matches('.thq-ed-caret'),
        wylaczona:e.matches(':disabled,[aria-disabled=true]'),
        potwierdzenie:e.matches('[aria-haspopup=dialog]'),
        karta:e.closest('.thq-ed-sheet,.thq-ed-side')!==null,
        nawigacja:e.closest('.thq-ed-tabs,.thq-ed-nav')!==null,
        wybrana:e.matches('[aria-current=true],[aria-current=page],[aria-selected=true],[aria-pressed=true],[aria-checked=true],.is-on'),
        obcy:typ==='a' && !!e.href && (e.origin !== location.origin || e.pathname !== location.pathname)});
    }
    return wynik;
  }
  window.spis = () => lista().map(({e,...d}) => d);
  window.cel = id => lista().find(x => x.id===id)?.e;
  const styl = e => {
    const s = getComputedStyle(e);
    return [s.backgroundColor,s.color,s.boxShadow,s.borderColor,s.outline,s.transform,s.opacity,s.filter,s.textDecoration].join(';');
  };
  const wyglad = e => styl(e)+'/'+styl(e.parentElement || e);
  let proba;
  for (const typ of ['longtask','layout-shift']) new PerformanceObserver(l => {
    if (!proba) return;
    for (const x of l.getEntries()) if (x.startTime >= proba.start) {
      if (typ==='longtask') proba.zadania.push(Math.round(x.duration));
      else proba.skok += x.value; // także hadRecentInput: właśnie takie przeskoki nas interesują
    }
  }).observe({type:typ});
  window.kluczeOsi = e => [...e.closest('.j-os').querySelectorAll(':scope > [data-wpis], :scope > [data-pozycja]')]
    .map(w => w.hasAttribute('data-wpis') ? 'w:' + w.dataset.wpis : 'p:' + w.dataset.pozycja);
  window.przygotuj = e => {
    e.scrollIntoView({block:'center',inline:'nearest',behavior:'instant'});
    const przed = wyglad(e);
    e.focus({preventScroll:true});
    const s = getComputedStyle(e);
    const fokus = e.matches(':focus') && (przed !== wyglad(e) ||
      (s.outlineStyle !== 'none' && parseFloat(s.outlineWidth)>0 && s.outlineColor !== 'transparent'));
    if (e.matches(':focus')) e.blur();
    return fokus;
  };
  window.punktKlikniecia = e => {
    if (!e.isConnected) return {dostepna:false,stan:'zniknęła'};
    const r = e.getBoundingClientRect();
    if (!r.width || !r.height || r.right <= 0 || r.bottom <= 0 || r.left >= innerWidth || r.top >= innerHeight)
      return {dostepna:false,stan:'poza widokiem'};
    let przeszkoda = '';
    const x = (Math.max(0,r.left)+Math.min(innerWidth,r.right))/2;
    const y = (Math.max(0,r.top)+Math.min(innerHeight,r.bottom))/2;
    for (const [a,b] of [[x,y],[r.left+4,y],[r.right-4,y],[x,r.top+3],[x,r.bottom-3]]) {
      const t = document.elementFromPoint(a,b);
      let kontrolka = t;
      while (kontrolka && kontrolka !== e && !kontrolka.matches(selektor) && !kontrolka.onclick && !kliki.has(kontrolka))
        kontrolka = kontrolka.parentElement;
      if (kontrolka === e)
        return {x:a,y:b,dostepna:true};
      if (!przeszkoda && t) przeszkoda = [t.localName,...t.classList].join('.').slice(0,120);
    }
    return {dostepna:false,stan:'zasłonięta',przeszkoda};
  };
  window.mierz = e => {
    const przed = styl(e), stan = () => [e.isConnected,e.checked,e.value,e.open,e.ariaExpanded,e.ariaSelected,e.ariaPressed,
      e.ariaLabel,e.className,document.activeElement===e && e.matches('input,textarea,select'),scrollX,scrollY].join('|');
    const formularz = e.closest('form'), pole = document.querySelector('[data-kompozytor]');
    const szkic = pole?.value;
    const pola = e.matches('[data-akcja]') && [...document.querySelectorAll('.j-eks input')];
    const wybor = pola && pola.map(x => x.checked);
    const s0 = stan();
    const torAudio = e.matches('.thq-ed-track.is-audio :is(.thq-ed-add,.thq-ed-lane)') && e.closest('.thq-ed');
    const widacAudio = () => {
      const menu = torAudio.querySelector('.thq-ed-audio');
      return !!menu && widac(menu);
    };
    const audioOtwarte = torAudio ? widacAudio() : null;
    const zaznaczony = e.matches('.thq-ed-item.is-sel');
    const os = e.matches('.thq-ed-track.is-audio,.thq-ed-track.is-text') && e.closest('.thq-ed.is-mobile');
    const odznaczanie = os ? !!os.querySelector('.thq-ed-item.is-sel') : null;
    const p = proba = {start:Infinity,ms:null,nacisk:false,zadania:[],skok:0,klik:false};
    let zmiana = false;
    const mo = new MutationObserver(rs => {
      if (!p.klik) return;
      zmiana ||= rs.some(r => {
        const a = r.target.nodeType===1 ? r.target : r.target.parentElement;
        return a && !a.closest('script,style,svg,.j-robot') && widac(a) &&
          (r.type!=='attributes' || r.oldValue!==a.getAttribute(r.attributeName));
      });
    });
    mo.observe(document.body,{subtree:true,childList:true,characterData:true,attributes:true,attributeOldValue:true,
      attributeFilter:['class','hidden','open','aria-expanded','aria-checked','aria-selected','aria-pressed','aria-label','disabled']});
    const ctrl = new AbortController();
    const wez = (typ,fn) => addEventListener(typ,fn,{capture:true,once:true,signal:ctrl.signal});
    const podpowiedz = e.matches('.j-podp-b');
    let oczekiwany;
    if (podpowiedz) wez('jarvo-kompozytor', ev => {
      if (p.klik && ev.detail?.k === 'nowa') oczekiwany = ev.detail.tekst;
    });
    const wpisano = () => typeof oczekiwany === 'string' && !!oczekiwany.trim() &&
      pole?.isConnected && pole.value === oczekiwany && document.activeElement === pole;
    wez('pointerdown', ev => { p.start = ev.timeStamp; });
    wez('click', ev => {
      // Chrome na dotyku potrafi przesunąć klik z wąskiej przerwy na klip lub przycisk.
      p.innyCel = !!os && e.contains(ev.target) && ev.target !== e;
      p.klik = !p.innyCel && e.contains(ev.target);
      p.od = ev.timeStamp;
    });
    if (formularz) wez('invalid', ev => { if (p.klik && formularz.contains(ev.target)) zmiana = true; });
    function klatka() {
      if (proba!==p) return;
      if (!p.klik && e.matches(':active') && styl(e)!==przed) p.nacisk = true;
      if (p.klik && (podpowiedz ? wpisano() : zmiana || stan()!==s0 || pole?.value!==szkic ||
          (wybor && pola.some((x,i) => x.checked!==wybor[i])))) {
        p.ms = Math.round(performance.now()-p.od);
        p.od_dotkniecia = Math.round(performance.now()-p.start);
      } else requestAnimationFrame(klatka);
    }
    requestAnimationFrame(klatka);
    window.koniec = async () => {
      const t = performance.now();
      while (performance.now()-t < (p.ms===null ? 350 : 100)) await new Promise(requestAnimationFrame);
      mo.disconnect(); ctrl.abort(); proba = null;
      return {ms:p.ms,od_dotkniecia:p.od_dotkniecia,nacisk:p.nacisk,zadania:p.zadania,klik:p.klik,skok:+p.skok.toFixed(5),
        wpisano:podpowiedz ? !!wpisano() : null, ten_sam_szkic:podpowiedz && oczekiwany===szkic,
        ponowny_wybor:zaznaczony && e.isConnected && e.matches('.thq-ed-item.is-sel'),
        audio_przed:audioOtwarte, audio_po:torAudio ? widacAudio() : null,
        odznaczanie, inny_cel:!!p.innyCel, pozostalo:os && !!os.querySelector('.thq-ed-item.is-sel')};
    };
  };
})();
"""


def trasy(pg, root):
    osoby = pg.evaluate("""async () => {
      const r = await fetch('/api/plugins/jarvo-hq/app',{headers:{'X-Jarvo-Request':'1',
        'X-Hermes-Session-Token':window.__HERMES_SESSION_TOKEN__}});
      if (!r.ok) throw Error('app: '+r.status);
      const d = await r.json(); return d.rozmowcy.filter(x=>x.klucz).map(x=>[x.klucz,!!x.podagenci?.length]);
    }""")
    aplikacje = sorted(p.parent.parent.name for p in (root / 'dane/profiles').glob('*/app/app.json'))
    lista = (['#/', '#/nowa'] + ['#/o/' + k for k, _ in osoby] + ['#/mozg', '#/aktualizacje',
            time.strftime('#/aktualizacje/%Y-%m-%d'), '#/os', '#/os?q=jarvo', '#/ustawienia']
            + ['#/ustawienia/' + s for s in SEKCJE] + ['#/app/' + a for a in aplikacje])
    return lista, ['#/o/' + k for k, ma in osoby if ma]


def film(root, nazwa):
    plik = root / 'dane/jarvo/workspaces/operator-obchod' / nazwa / 'probka.mp4'
    plik.parent.mkdir(exist_ok=True, parents=True)
    subprocess.run([os.environ.get('OBCHOD_FFMPEG', 'ffmpeg'), '-v', 'error', '-y', '-f', 'lavfi', '-i',
                    'testsrc=duration=2:size=320x568:rate=25', '-f', 'lavfi', '-i', 'sine=duration=2',
                    '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-c:a', 'aac', str(plik)], check=True)
    return ROZMOWA + '?n=edytor&p=' + quote(str(plik), safe='')


def otworz(pg, trasa, stan):
    if stan == 'spotkanie':
        pg.locator('.j-poz[data-krok=imie] .j-poz-pomin').wait_for(timeout=15000)
        return
    if pg.url.partition('#')[2] != trasa[1:]:
        pg.evaluate('h => { location.hash = h }', trasa)
        pg.wait_for_timeout(160)
    if stan.startswith('edytor:'):
        pg.locator('.thq-ed .thq-ed-item.is-clip').first.wait_for(timeout=20000)
        if pg.locator('.thq-ed-back').is_visible():
            pg.locator('.thq-ed-back').click()
        tab = pg.locator('.thq-ed-tabs button,.thq-ed-nav:not(.is-ctx) button').nth(int(stan.split(':')[1]))
        if not tab.evaluate("e => e.classList.contains('is-on')"):
            tab.click()
    elif stan in ('tekst', 'załącznik'):
        if stan == 'tekst':
            pg.locator(POLE).first.fill('Próba panelu')
        elif not pg.locator('.j-zal-x').count():
            pg.locator('.j-komp input[type=file]').first.set_input_files(
                {'name': 'proba.txt', 'mimeType': 'text/plain', 'buffer': b'Jarvo'})
            pg.locator('.j-zal-x').first.wait_for(timeout=5000)
    elif stan == 'odpowiedź':
        pg.locator('[data-odpowiedz]').first.click()
        pg.locator('#rap-odp-pole,[data-kompozytor]').first.wait_for()
    elif stan == 'notatka':
        pg.locator('.j-mozg-naj,.j-mozg-wbud,.j-mozg-x').first.wait_for(timeout=15000)
        if not pg.locator('.j-mozg-x').count():
            if not pg.locator('.j-mozg-naj').count():
                pg.locator('.j-mozg-wbud').click()
            if pg.locator('.j-mozg-naj').count():
                pg.locator('.j-mozg-naj').click()
            else:
                pg.locator('.j-mozg input[type=search]').first.fill('Jarvo')
                pg.locator('#j-mozg-wyniki [role=option]').first.click()
            pg.locator('.j-mozg-x').first.wait_for()
    elif stan:
        przycisk, otwarte = {
            'menu': ('.j-gora [aria-haspopup=menu]', '.j-menu'),
            'model': ('.j-pig-w .j-pig', '.j-wys.is-model'), 'Do': ('.j-do-b', '.j-lista-ag'),
            'licznik': ('.j-pig-k', '.j-wk-liczby'), 'pasek': ('.j-menu-btn', '.is-wysuniety .j-pasek'),
            'kalendarz': ('.j-osf .j-rap-data', '.j-osf .j-kal'),
            'podagenci': ('.j-po-g', '.j-po-g[aria-expanded=true]'), 'Reaktor': (None, '.j-reaktor'),
        }[stan]
        if not pg.locator(otwarte).first.is_visible():
            if przycisk:
                pg.locator(przycisk).first.click()
            pg.locator(otwarte).first.wait_for()
            pg.wait_for_timeout(350 if stan in ('pasek', 'model') else 180)
    elif trasa == '#/mozg':
        pg.locator('.j-mozg-wbud,.j-mozg-naj').first.wait_for(timeout=15000)
    elif trasa == '#/os?q=jarvo':
        pg.locator('input[type=search]').first.wait_for()
    elif trasa.startswith('#/ustawienia'):
        pg.locator('.j-ust').wait_for()


def _sprawdz_eksport(pg, ekran):
    """Kwadrat wyboru jest mniejszy od etykiety. Sprawdź obie części wiersza poza kwadratem."""
    etykiety = pg.locator('label.j-eks-l')
    pola = etykiety.locator('input[type=checkbox]')

    def wybor():
        return pola.evaluate_all('xs => xs.map(x => x.checked)')

    pierwotny = wybor()
    if not pierwotny or len(pierwotny) != etykiety.count():
        ekran['bledy'].append('brak pól lub etykiet eksportu')
        return
    for i, zaznaczone in enumerate(pierwotny):
        etykieta = etykiety.nth(i)
        if not etykieta.evaluate('e => e.offsetWidth >= 44 && e.offsetHeight >= 44'):
            ekran['bledy'].append(f'eksport: etykieta {i} poniżej 44 px')
        etykieta.locator('b').tap(timeout=2000)
        oczekiwany = pierwotny.copy()
        oczekiwany[i] = not zaznaczone
        if wybor() != oczekiwany:
            ekran['bledy'].append(f'eksport: dotyk nazwy {i} nie zmienił wyłącznie jej pola')
            return
        etykieta.locator('small').tap(timeout=2000)
        if wybor() != pierwotny:
            ekran['bledy'].append(f'eksport: dotyk opisu {i} nie przywrócił wyboru')
            return
    ekran['etykiety_eksportu'] = len(pierwotny)


def nacisnij(pg, cdp, ramka, el, tel):
    pg.keyboard.press('Shift')  # modalność klawiatury dla :focus-visible
    pierwszy, fokus = el.evaluate("""e => [e.matches('.j-wczesniej')
        ? kluczeOsi(e)[0] : null, przygotuj(e)]""")
    # Po opuszczeniu wyszukiwarki zmienia się wysokość arkusza. Mierz dopiero docelową pozycję.
    el.wait_for_element_state('stable')
    pkt = el.evaluate('e => punktKlikniecia(e)')
    pkt['fokus'] = fokus
    if pierwszy and pkt.get('stan') == 'poza widokiem':
        # Przewinięcie może uruchomić doładowanie przed kliknięciem. Nowa wiadomość na końcu nie wystarcza.
        ile = el.evaluate('(e, id) => kluczeOsi(e).indexOf(id)', pierwszy)
        if ile > 0:
            return {'stan': 'doładowano przy przewijaniu', 'starsze': ile, 'fokus': fokus}
    if not pkt['dostepna']:
        return pkt
    x, y = pkt['x'], pkt['y']
    if ramka != pg.main_frame:
        box = ramka.frame_element().bounding_box()
        x, y = x + box['x'], y + box['y']
    if not tel:
        pg.mouse.move(x, y)
    if el.evaluate("e => e.matches('.thq-ed-vol')"):
        # Nieaktywna linia na telefonie ma pointer-events:none. Testujemy tylko dostępną linię.
        przed = el.get_attribute('title')
        dy = el.evaluate("""e => {
          const r = e.parentElement.getBoundingClientRect(), l = e.getBoundingClientRect();
          return (l.top + l.bottom > r.top + r.bottom ? -1 : 1) * Math.max(8, r.height / 5);
        }""")
        if tel:
            cdp.send('Input.dispatchTouchEvent', {'type': 'touchStart', 'touchPoints': [{'x': x, 'y': y}]})
            try:
                for i in range(1, 5):
                    cdp.send('Input.dispatchTouchEvent', {'type': 'touchMove', 'touchPoints': [{'x': x, 'y': y + dy*i/4}]})
            finally:
                cdp.send('Input.dispatchTouchEvent', {'type': 'touchEnd', 'touchPoints': []})
        else:
            pg.mouse.down()
            try:
                pg.mouse.move(x, y + dy, steps=4)
            finally:
                pg.mouse.up()
        ramka.wait_for_function('([e, t]) => e.isConnected && e.title !== t', arg=[el, przed], timeout=1500)
        return {'stan': 'zmiana głośności', 'fokus': pkt['fokus'], 'ms': None,
                'przed': przed, 'poziom': el.get_attribute('title')}
    el.evaluate('e => mierz(e)')
    if tel:
        cdp.send('Input.dispatchTouchEvent', {'type': 'touchStart', 'touchPoints': [{'x': x, 'y': y}]})
    else:
        pg.mouse.down()
    pg.wait_for_timeout(45)
    puszczenie = time.monotonic()
    if tel:
        cdp.send('Input.dispatchTouchEvent', {'type': 'touchEnd', 'touchPoints': []})
    else:
        pg.mouse.up()
    d = ramka.evaluate('() => koniec()')
    d['fokus'] = pkt['fokus']
    d['puszczenie'] = puszczenie
    d['stan'] = ('dotyk przesunięty na element toru' if d['inny_cel'] else 'brak kliknięcia' if not d['klik']
                 else 'bez zmiany' if d['ms'] is None else 'ok')
    return d


def sprawdz_powtorzenie(pg, cdp, ramka, el, tel, k):
    """Drugi wybór musi przywrócić fokus również wtedy, gdy treść szkicu już się zgadza."""
    if not k.get('wpisano'):
        return
    drugi = nacisnij(pg, cdp, ramka, el, tel)
    k['powtorka_szkicu'] = bool(drugi.get('ten_sam_szkic') and drugi.get('wpisano') and drugi['stan'] == 'ok')
    k['powtorka_ms'] = drugi.get('ms')
    if not k['powtorka_szkicu']:
        k['bledy'].append('Ponowny wybór podpowiedzi nie potwierdził tego samego tekstu i fokusu')


def ochrona(k):
    if k['wylaczona']:
        return 'wyłączona'
    if k['obcy']:
        return 'poza panelem'
    if re.search(r'usuń|wyloguj|odinstaluj|zapłać|kup\b|delete|log out|uninstall|pay\b|wyczyść(?! szukanie)|opróżnij', k['nazwa'], re.I):
        if not k['potwierdzenie']:
            return 'bez potwierdzenia'
    if 'j-wyslij' in k['klasa'] or re.search(r'^(wyślij|send|uruchom|zainstaluj|pobierz model|restart)', k['nazwa'], re.I):
        return 'bez zlecania pracy'
    return None


def proba_przerwania_gestu(pg, cdp):
    """Przerwanie regulacji głośności przez telefon musi zakończyć gest przed następnym dotykiem."""
    klip = pg.locator('.thq-ed-item.is-clip').first
    klip.tap(timeout=20000)
    linia = klip.locator('.thq-ed-vol')
    r = linia.bounding_box()
    x, y = r['x'] + r['width'] / 2, r['y'] + r['height'] / 2
    przed = linia.get_attribute('title')

    def przesun(x, y, dy, koniec):
        cdp.send('Input.dispatchTouchEvent', {'type': 'touchStart', 'touchPoints': [{'x': x, 'y': y}]})
        try:
            cdp.send('Input.dispatchTouchEvent', {'type': 'touchMove', 'touchPoints': [{'x': x, 'y': y + dy}]})
        finally:
            cdp.send('Input.dispatchTouchEvent', {'type': koniec, 'touchPoints': []})

    przesun(x, y, 12, 'touchCancel')
    pg.wait_for_function('([e, t]) => e.title !== t', arg=[linia.element_handle(), przed])
    po = linia.get_attribute('title')
    przesun(30, 95, 80, 'touchEnd')
    pg.evaluate('() => new Promise(ok => requestAnimationFrame(() => requestAnimationFrame(() => ok())))')
    if linia.get_attribute('title') != po:
        return 'po anulowaniu gestu kolejny dotyk nadal zmienia głośność'
    return None


def proba_ciecia(pg):
    """Nowy klip 25 fps. Napis zaczyna się w klatce 15, wskaźnik wraca do klatki 5."""
    nav = pg.locator('.thq-ed-nav')
    klipy = pg.locator('.thq-ed-item.is-clip')
    napisy = pg.locator('.thq-ed-item.is-text')
    klipy.first.wait_for(timeout=20000)
    for _ in range(15):
        pg.keyboard.press('ArrowRight')
    nav.get_by_text('Tekst', exact=True).tap()
    napisy.first.wait_for()
    pg.locator('.thq-ed-sheet header button').tap()
    for _ in range(10):
        pg.keyboard.press('ArrowLeft')
    nav.get_by_text('Tnij', exact=True).tap()
    pg.locator('.thq-ed-banner').filter(has_text='Przesuń wskaźnik').wait_for()
    if klipy.count() != 1 or napisy.count() != 1:
        return 'próba cięcia przed napisem zmieniła oś'
    nav.locator('.thq-ed-back').tap()
    nav.get_by_text('Edytuj', exact=True).tap()
    nav.get_by_text('Tnij', exact=True).tap()
    klipy.nth(1).wait_for()
    if klipy.count() != 2 or napisy.count() != 1:
        return 'cięcie obrazu naruszyło napis lub liczbę klipów'
    pg.locator('.thq-ed-item.is-clip.is-sel').wait_for()
    for rodzaj in ('text', 'audio'):
        tor = pg.locator('.thq-ed-track.is-' + rodzaj)
        punkt = tor.evaluate('e => punktKlikniecia(e)')
        if not punkt['dostepna']:
            return f'brak dostępnego tła ścieżki {rodzaj} do odznaczenia klipu'
        tor.evaluate('e => mierz(e)')
        pg.touchscreen.tap(punkt['x'], punkt['y'])
        wynik = pg.evaluate('() => koniec()')
        if not wynik['klik'] or not wynik['odznaczanie'] or wynik['pozostalo']:
            return f'tło ścieżki {rodzaj}: nie potwierdzono trafienia i odznaczenia klipu'
        if rodzaj == 'text':
            klipy.nth(1).tap()
            pg.locator('.thq-ed-item.is-clip.is-sel').wait_for()
            # Przycisk „Dodaj audio” podąża za wskaźnikiem. W klatce 5 zostawia tylko 13 px tła.
            for _ in range(15):
                pg.keyboard.press('ArrowRight')
            tor.element_handle().wait_for_element_state('stable')
    audio = tor.locator('.thq-ed-add')
    audio.tap()
    pg.locator('.thq-ed-track.is-audio .thq-ed-add[aria-pressed=true]').wait_for()
    pg.locator('.thq-ed-sheet .thq-ed-audio').wait_for()
    tor.locator('.thq-ed-lane').tap()
    pg.locator('.thq-ed-sheet .thq-ed-audio').wait_for()
    return None


def obchod(browser, root, out, wynik, tel):
    from playwright.sync_api import Error, TimeoutError as PlaywrightTimeout
    tryb = 'tel' if tel else 'pc'
    w, h = (390, 844) if tel else (1366, 900)
    kontekst = browser.new_context(viewport={'width': w, 'height': h}, has_touch=tel, is_mobile=tel,
                                   locale='pl-PL', color_scheme='dark')
    kontekst.add_init_script(START)
    pg = kontekst.new_page()
    pg.set_default_timeout(2200)
    cdp = kontekst.new_cdp_session(pg)
    bledy, system = [], []
    pg.on('pageerror', lambda e: bledy.append('JS ' + str(e)[:160]))
    pg.on('console', lambda m: m.type == 'error' and bledy.append('konsola ' + m.text[:160]))
    pg.on('response', lambda r: r.status >= 400 and bledy.append(f'HTTP {r.status} {r.request.method} {urlsplit(r.url).path}'))
    pg.on('dialog', lambda d: (system.append('potwierdzenie'), d.dismiss()))
    wybierak = []
    pg.on('filechooser', lambda _: wybierak.append(time.monotonic()))
    pg.on('download', lambda _: system.append('pobieranie'))
    pg.on('popup', lambda p: (system.append('nowe okno'), p.close()))
    pg.goto(os.environ['PANEL'] + '#/', timeout=30000)
    lista, z_podagentami = trasy(pg, root)
    film_url = film(root, f'klik-{tryb}-{int(time.time())}')
    ekrany = [('#/', 'spotkanie')] + [(t, '') for t in lista]
    ekrany += [(ROZMOWA, 'menu'), ('#/nowa', 'model'), ('#/nowa', 'Do'), ('#/nowa', 'tekst'),
               ('#/nowa', 'załącznik'), (ROZMOWA, 'licznik')]
    if not tel:
        ekrany.append(('#/o/s:gpu' if '#/o/s:gpu' in lista else ROZMOWA, 'Reaktor'))
    else:
        wynik.setdefault('poza_zakresem', []).append('tel: Reaktor ukryty do 1100 px')
    if not z_podagentami:
        wynik.setdefault('poza_zakresem', []).append(f'{tryb}: brak rozmów z podagentami')
    ekrany += [(trasa, 'podagenci') for trasa in z_podagentami]
    ekrany += [('#/mozg', 'notatka'), ('#/aktualizacje', 'odpowiedź')]
    if tel:
        ekrany += [(ROZMOWA, 'pasek'), ('#/os', 'kalendarz')]
    ekrany += [(film_url, f'edytor:{i}') for i in range(6 if tel else 5)]
    for nr, (trasa, stan) in enumerate(ekrany):
        nazwa = stan or trasa
        zdjecie = f'{tryb}-{nr:02}.jpg'
        ekran = {'tryb': tryb, 'ekran': nazwa, 'zrzut': zdjecie, 'bledy': []}
        wynik['ekrany'].append(ekran)
        try:
            if nr:
                pg.keyboard.press('Escape')
                if stan.startswith('edytor:'):
                    otworz(pg, ROZMOWA, '')
                    pg.wait_for_timeout(300)
                elif nr > 1:
                    # Nowe wejście usuwa warstwy, filtr, rozwinięcia i fokus poprzedniego widoku.
                    pg.evaluate('h => { location.hash = h }', trasa)
                    pg.reload(wait_until='domcontentloaded', timeout=15000)
                    pg.locator('.j-uklad').wait_for(timeout=10000)
            otworz(pg, trasa, stan)
            pg.wait_for_timeout(600)
            aktualna = '#' + pg.url.partition('#')[2]
            pg.screenshot(path=out / zdjecie, quality=75)
            ekran['bledy'].extend(bledy)
            bledy.clear()
            ekran['widok'] = pg.evaluate("""() => ({tekst:document.body.innerText.length,
              nadmiar:document.scrollingElement.scrollWidth-innerWidth,
              arkusze:[...document.styleSheets].filter(s=>s.href?.includes('/app-')).map(s=>[s.href.split('/').pop(),s.cssRules.length]),
              edytor:document.querySelector('.thq-ed')?.getBoundingClientRect().toJSON()})""")
            widok = ekran['widok']
            # oś floty w dniu bez zadań (czysta instalacja po północy) pokazuje sam nagłówek dnia i jedno zdanie
            krotki = trasa.startswith('#/app/') or trasa.partition('?')[0] in ('#/mozg', '#/os')
            if widok['tekst'] < (30 if krotki else 80) or widok['nadmiar'] > 2:
                ekran['bledy'].append('pusty ekran lub przelewanie w bok')
            if any(n < (301 if 'app-edytor-' in a else 5) for a, n in widok['arkusze']):
                ekran['bledy'].append('niepełny arkusz')
            if stan.startswith('edytor:'):
                r = widok.get('edytor', {})
                if r.get('width', 0) < w-2 or r.get('height', 0) < h-2 or not any('app-edytor-' in a for a, _ in widok['arkusze']):
                    ekran['bledy'].append('edytor bez pełnego okna lub stylów')
            if tel and trasa == '#/ustawienia/eksport':
                _sprawdz_eksport(pg, ekran)
                ekran['bledy'].extend(bledy)
                bledy.clear()
            kontrolki = [(i, k) for i, f in enumerate(pg.frames) if i == 0 or f.frame_element().is_visible()
                         for k in f.evaluate('() => spis()')]
            ekran['kontrolki'] = len(kontrolki)
            # Najpierw wnętrze, potem nawigacja. Pomiń zamyka ekran tylko raz.
            def kolejnosc(para):
                i, k = para
                zamyka = any(x in k['klasa'] for x in ('j-poz-pomin', 'j-zwin', 'j-menu-btn', 'j-mozg-x', 'j-got-b'))
                # Wyciszenie i wyodrębnienie zmieniają opis klipu i linii głośności. Sprawdź je przed tymi akcjami.
                tor = k['klasa'] in ('thq-ed-item', 'thq-ed-vol') and 'dB' in k['nazwa']
                # Kliknięcie nagłówka zwija grupę i usuwa jej modele z drzewa.
                if stan == 'model':
                    return (k['klasa'] == 'j-wm-g', -i)
                # Po dodaniu pierwszego dźwięku znika przycisk pustego toru. Gdy menu jest już otwarte,
                # sprawdź ponowne wejście przed dodawaniem efektów, bez przełączania innych narzędzi.
                pusty_tor = k['klasa'] == 'thq-ed-add' and k['wybrana']
                return (not pusty_tor, not tor, tor and k['klasa'] == 'thq-ed-vol',
                        k['nazwa'] in ('Zamknij edytor', 'Close the editor'), zamyka or k['eksport'],
                        k['klasa'] in ('j-inne', 'j-r-zwin') or 'j-podp-x' in k['klasa'],
                        k['nawigacja'], k['nazwa'] == 'Gotowe', not k['karta'], k['typ'] == 'a',
                        k['klasa'] == 'j-sz-p', -i)
            kontrolki.sort(key=kolejnosc)
            print(tryb, nazwa, len(kontrolki), flush=True)
            for i, k in kontrolki:
                k.update(tryb=tryb, ekran=nazwa, ramka=i, zrzut=zdjecie, bledy=[])
                wynik['kontrolki'].append(k)
                k['stan'] = ochrona(k)
                if k['stan']:
                    continue
                try:
                    if stan != 'spotkanie':
                        if stan.startswith('edytor:') and not pg.locator('.thq-ed').count():
                            otworz(pg, ROZMOWA, '')
                            otworz(pg, trasa, stan)
                        elif not stan.startswith('edytor:') and pg.url != os.environ['PANEL'] + aktualna:
                            otworz(pg, aktualna, '')
                        if stan in ('menu', 'model', 'Do', 'licznik', 'pasek', 'kalendarz'):
                            otworz(pg, trasa, stan)
                        if pg.locator('.j-poz-pomin').count():
                            pg.locator('.j-poz-pomin').click()
                            pg.wait_for_timeout(220)
                    ekran['bledy'].extend(bledy)
                    bledy.clear()
                    system.clear()
                    wybierak.clear()
                    if i >= len(pg.frames):
                        k['stan'] = 'brak ramki'
                        continue
                    f = pg.frames[i]
                    if stan == 'notatka' or trasa.startswith('#/ustawienia'):
                        # Po powrocie z innej trasy pasek może być gotowy wcześniej niż treść sekcji.
                        try:
                            el = f.wait_for_function('id => cel(id)', arg=k['id'], polling=100).as_element()
                        except PlaywrightTimeout:
                            k['stan'] = 'zniknęła'
                            continue
                    else:
                        el = f.evaluate_handle('id => cel(id)', k['id']).as_element()
                    if el is None and stan.startswith('edytor:'):
                        otworz(pg, ROZMOWA, '')
                        pg.wait_for_timeout(240)
                        otworz(pg, trasa, stan)
                        pg.wait_for_timeout(250)
                        el = f.evaluate_handle('id => cel(id)', k['id']).as_element()
                    if el is None:
                        k['stan'] = 'zniknęła'
                        continue
                    try:
                        k.update(nacisnij(pg, cdp, f, el, tel))
                        sprawdz_powtorzenie(pg, cdp, f, el, tel, k)
                        if trasa.startswith('#/ustawienia') and k['nazwa'] in ('Nowy agent', 'New agent'):
                            f.locator('.j-agent-f input[required]').first.wait_for()
                            k['formularz_agenta'] = True
                    finally:
                        el.dispose()
                    t0 = k.pop('puszczenie', None)
                    if wybierak and t0 is not None:
                        # To jest okno systemowe, nie zmiana DOM. Nie mieszamy go z czasami rAF.
                        k['stan'] = 'wybór pliku'
                        k['wybierak_ms'] = round((wybierak[0] - t0) * 1000)
                        k['ms'] = k['od_dotkniecia'] = None
                    elif system:
                        k['stan'] = ', '.join(system)
                    elif k.get('wpisano') is False:
                        k['stan'] = 'błąd próby'
                        k['powod'] = 'Podpowiedź nie wstawiła właściwego tekstu lub nie ustawiła kursora w polu'
                    elif k.get('klik') and k.get('audio_przed') is not None:
                        if not k['audio_po']:
                            k['stan'] = 'błąd próby'
                            k['powod'] = 'Po kliknięciu nie widać narzędzi dźwięku'
                        elif k['audio_przed']:
                            k['stan'] = 'już wybrana'
                            k['ms'] = k['od_dotkniecia'] = None
                    elif k.get('klik') and k.get('odznaczanie') is True and k['pozostalo']:
                        k['stan'] = 'błąd próby'
                        k['powod'] = 'Po dotknięciu tła element pozostał zaznaczony'
                    elif k.get('klik') and k.get('odznaczanie') is False and not k['pozostalo']:
                        # Ruch podglądu nie jest reakcją pustego toru na dotyk.
                        k['stan'] = 'brak zaznaczenia do zdjęcia'
                        k['ms'] = k['od_dotkniecia'] = None
                    elif k['stan'] == 'bez zmiany' and (k['wybrana'] or k.get('ponowny_wybor')):
                        k['stan'] = 'już wybrana'
                    if (k.get('ms') or 0) > 100 or bledy:
                        k['po'] = f'po-{len(wynik["kontrolki"])}.jpg'
                        pg.screenshot(path=out / k['po'], quality=75)
                    odwroc = ODWROC.get(k['klasa'])
                    if odwroc and k.get('klik') and pg.locator(odwroc).first.is_visible():
                        pg.locator(odwroc).first.click()
                    if k['klasa'] == 'j-link.j-glos-b' and pg.locator('.j-glos-p').count():
                        pg.locator('.j-glos-b').click()
                    if pg.locator('.j-uklad.is-zwiniety .j-menu-btn:visible').count() and not tel:
                        pg.locator('.j-menu-btn:visible').first.click()
                    if not stan.startswith('edytor:') and stan not in ('menu', 'model', 'Do', 'licznik', 'pasek') and pg.locator(
                            '.j-wys:visible,.j-menu:visible,.j-lista-ag:visible,.j-okno:visible,.j-uklad.is-wysuniety').count():
                        pg.keyboard.press('Escape')
                    if trasa == '#/ustawienia/jezyk' and k['nazwa'] == 'English':
                        pg.get_by_text('Polski', exact=True).first.click()
                except Error as e:
                    k['stan'] = 'błąd próby'
                    k['powod'] = str(e).splitlines()[0][:140]
                finally:
                    k['bledy'].extend(bledy)
                    bledy.clear()
            if pg.locator('.j-poz-pomin').is_visible():
                pg.locator('.j-poz-pomin').click()
                if stan == 'spotkanie':
                    ekran['bledy'].append('Pomiń wymagało drugiej próby')
        except PlaywrightTimeout as e:
            ekran['brak'] = str(e).splitlines()[0]
            print(tryb, nazwa, 'brak:', ekran['brak'], flush=True)
        except Error as e:
            ekran['bledy'].append('Playwright: ' + str(e).splitlines()[0][:160])
        finally:
            ekran['bledy'].extend(bledy)
            bledy.clear()
    if tel:
        try:
            otworz(pg, ROZMOWA, '')
            pg.locator('.thq-ed').wait_for(state='detached')
            pg.goto(os.environ['PANEL'] + film(root, f'ciecie-{int(time.time())}'), timeout=30000)
            problem = proba_ciecia(pg)
            if not problem:
                otworz(pg, ROZMOWA, '')
                pg.locator('.thq-ed').wait_for(state='detached')
                pg.goto(os.environ['PANEL'] + film(root, f'gest-{int(time.time())}'), timeout=30000)
                problem = proba_przerwania_gestu(pg, cdp)
        except Error as e:
            problem = str(e).splitlines()[0][:160]
        wynik['ciecie'] = [*bledy, *([problem] if problem else [])]
    kontekst.close()


def za_mala(k):
    # Podczas animacji Chromium zwraca np. 43.999996 zamiast 44 px. Zachowaj ułamki układu (1/64 px).
    return k['tryb'] == 'tel' and round(min(k['w'], k['h']), 3) < 44


def bramka(wynik):
    """Próg osobno dla obu ekranów, również gdy nie ma ani jednej próbki."""
    problemy = [f'tel: cięcie: {blad}' for blad in wynik.get('ciecie', [])]
    for tryb in ('pc', 'tel'):
        ekrany = [e for e in wynik['ekrany'] if e['tryb'] == tryb]
        lista = [k for k in wynik['kontrolki'] if k['tryb'] == tryb]
        czasy = sorted(k['ms'] for k in lista if k.get('ms') is not None)
        if not ekrany or not czasy or len(czasy) < .6 * len(lista):
            problemy.append(f'{tryb}: tylko {len(czasy)}/{len(lista)} czasów')
        if czasy:
            p95 = czasy[math.ceil(.95 * len(czasy))-1]
            if p95 > 100:
                problemy.append(f'{tryb}: p95 {p95} ms > 100 ms')
        for e in ekrany:
            if 'brak' in e or not e.get('kontrolki'):
                problemy.append(f"{tryb}: brak widoku lub kontrolek: {e['ekran']}")
        bledy = sum(len(x['bledy']) for x in ekrany + lista)
        if bledy:
            problemy.append(f'{tryb}: liczba błędów: {bledy}')
        for k in lista:
            if k['stan'] in ('błąd próby', 'brak ramki', 'bez zmiany') or (
                    k['stan'] == 'brak kliknięcia' and (k['przycisk'] or k.get('odznaczanie') is True)):
                problemy.append(f"{tryb}: {k['ekran']} {k['nazwa']}: {k['stan']}")
            if k['przycisk'] and za_mala(k):
                problemy.append(f"tel: {k['ekran']} {k['nazwa']} poniżej 44 px")
    return problemy


def podsumuj(wynik, out):
    lista = wynik['kontrolki']
    czasy = sorted(k['ms'] for k in lista if k.get('ms') is not None)
    bledy = [(k, b) for k in wynik['ekrany'] + lista for b in k['bledy']]
    for k in lista:
        k['mala'] = za_mala(k)
    liczby = dict(kontrolki=len(lista), zmierzone=len(czasy), mediana=statistics.median(czasy) if czasy else None,
                  p95=czasy[math.ceil(.95 * len(czasy))-1] if czasy else None, ponad100=sum(t > 100 for t in czasy),
                  bledy=len(bledy), male=sum(k['mala'] for k in lista), martwe=sum(k['stan'] == 'bez zmiany' for k in lista),
                  bez_klikniecia=sum(k['stan'] == 'brak kliknięcia' for k in lista),
                  zasloniete=sum(k['stan'] == 'zasłonięta' for k in lista),
                  poza_widokiem=sum(k['stan'] == 'poza widokiem' for k in lista),
                  doladowano=sum(k['stan'] == 'doładowano przy przewijaniu' for k in lista),
                  powtorki_szkicu=sum(k.get('powtorka_szkicu') is True for k in lista),
                  zniknely=sum(k['stan'] == 'zniknęła' for k in lista),
                  braki=sum('brak' in e for e in wynik['ekrany']), poza_zakresem=len(wynik.get('poza_zakresem', [])))
    wynik['liczby'] = liczby
    wynik['problemy'] = bramka(wynik)
    print(wynik['wersja'], liczby, flush=True)
    (out / 'wynik.json').write_text(json.dumps(wynik, ensure_ascii=False, indent=1), encoding='utf-8')
    linie = ['# Obchód ' + wynik['wersja'], '', ', '.join(f'{a}: {b}' for a, b in liczby.items()), '',
             '## Bramka', *['* ' + p for p in wynik['problemy']], '',
             '## Poza zakresem próby', *['* ' + p for p in wynik.get('poza_zakresem', [])], '',
             '## Błędy', *[f"* {k['tryb']} {k['ekran']}: {b}" for k, b in bledy], '', '## Brak danych',
             *[f"* {e['tryb']} {e['ekran']}: {e['brak']}" for e in wynik['ekrany'] if 'brak' in e], '',
             '## Kontrolki od najwolniejszej', '',
             '| Ekran | Kontrolka | ms | Wybierak ms | Stan | px | <44 | Fokus | Nacisk | Długie zadania (ms) | Skok |',
             '|:--|:--|--:|--:|:--|:--|:--|:--|:--|:--|--:|']
    for k in sorted(lista, key=lambda x: x.get('ms') or 0, reverse=True):
        opis = k['nazwa'].replace('|', '/')
        pola = [f"[{k['tryb']} {k['ekran']}]({k.get('po', k['zrzut'])})", opis, k.get('ms'), k.get('wybierak_ms'), k['stan'],
                f"{k['w']:.1f}×{k['h']:.1f}", 'tak' if k['mala'] else '', k.get('fokus'), k.get('nacisk'),
                k.get('zadania'), k.get('skok')]
        linie.append('| ' + ' | '.join('' if x is None else str(x) for x in pola) + ' |')
    (out / 'wynik.md').write_text('\n'.join(linie) + '\n', encoding='utf-8')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bramka', action='store_true', help='kod 1 po zapisaniu wyników przy naruszeniu progu')
    args = parser.parse_args()
    root, out = Path(os.environ['OBCHOD_ROOT']), Path(os.environ['OBCHOD_OUT'])
    if root.resolve() != Path('/data/home/lok2/jarvo') or os.environ['PANEL'] != 'http://127.0.0.1:9119/jarvo':
        parser.error('Tylko na-czystej na InstaBox, nigdy panel właściciela.')
    modele = root / 'dane/jarvo/models'
    wynik = {'wersja': (root / 'program/app/current').resolve().name, 'ekrany': [], 'kontrolki': [],
             'lektor': {'program': (root / 'program/bin-floty/jarvo-tts').is_file(),
                        'pl': (modele / 'matcha-pl/meski/matcha_pl_t2.onnx').is_file(),
                        'en': (modele / 'paradee/paradee_int8.onnx').is_file()}}
    from playwright.sync_api import sync_playwright
    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=os.environ['OBCHOD_CHROME'], args=os.environ['OBCHOD_CHROME_ARGS'].split())
        try:
            for tel in (False, True):
                obchod(browser, root, out, wynik, tel)
        finally:
            browser.close()
            podsumuj(wynik, out)
    if args.bramka and wynik['problemy']:
        raise SystemExit('\n'.join(wynik['problemy']))


if __name__ == '__main__':
    main()
