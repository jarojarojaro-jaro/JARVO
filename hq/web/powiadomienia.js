// Plik jest serwowany pod /dashboard-plugins/jarvo-hq/dist/. Nie przechwytuje ruchu panelu.
self.addEventListener("notificationclick", (e) => {
  e.notification.close();
  const trasa = e.notification.data;
  if (typeof trasa !== "string" || !/^#\/(o|app)\//.test(trasa)) return;
  e.waitUntil(otworzPanel(trasa));
});

async function otworzPanel(trasa) {
  const panel = new URL("../../../jarvo", self.location.href);
  const karty = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
  const karta = karty.find((k) => {
    const u = new URL(k.url);
    return u.origin === panel.origin && u.pathname.replace(/\/$/, "") === panel.pathname;
  });
  if (karta) {
    // Zmiana przez nawigację aplikacji chroni otwartą edycję i szkic.
    karta.postMessage({ rozmowaJarva: trasa });
    return karta.focus();
  }
  panel.hash = trasa;
  return self.clients.openWindow(panel.href);
}
