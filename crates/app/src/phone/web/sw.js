"use strict";

/** Shows what Kiln sent, and takes back the notifications of what no longer waits. */
self.addEventListener("push", (event) => {
  const sent = event.data.json();
  event.waitUntil((async () => {
    await self.registration.showNotification(sent.title, {
      tag: sent.anchor, data: sent.anchor, icon: "/icon-256.png",
    });
    for (const shown of await self.registration.getNotifications()) {
      if (shown.data !== sent.anchor && !sent.open.includes(shown.data)) shown.close();
    }
  })());
});

/** A press opens the card: in the app that is open, else in a new one. */
self.addEventListener("notificationclick", (event) => {
  const anchor = event.notification.data;
  event.notification.close();
  event.waitUntil((async () => {
    const [open] = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
    if (!open) return self.clients.openWindow(`/#${anchor}`);
    await open.focus();
    open.postMessage(anchor);
  })());
});
