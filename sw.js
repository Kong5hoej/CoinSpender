// Network first, so a new version shows up on the next launch; the cache only lets the
// installed app (and an already-downloaded OCR engine) open without a connection.
// shortcut: old files are never evicted; add versioned cache cleanup if storage becomes a complaint.
self.addEventListener("fetch", (event) => {
  const { request } = event;
  // Requests that carry a login (everything to Supabase) are never cached: on a shared phone
  // the next person must not be served the previous person's expenses.
  if (request.method !== "GET" || !request.url.startsWith("http") || request.headers.has("authorization")) return;
  event.respondWith(
    // no-cache = always revalidate: glue.js keeps its URL across deploys, and a stale copy
    // next to a fresh index.html fails the integrity check and blanks the app.
    fetch(request, { cache: "no-cache" })
      .then((response) => {
        if (response.ok) {
          const copy = response.clone();
          caches.open("coinspender").then((cache) => cache.put(request, copy));
        }
        return response;
      })
      .catch(async () => (await caches.match(request)) ?? Response.error())
  );
});
