// The only JavaScript in the app: thin wrappers over browser APIs. All logic lives in Rust.
// Versions are pinned on purpose: these libraries run inside the app, next to the user's data.
const SUPABASE = "https://cdn.jsdelivr.net/npm/@supabase/supabase-js@2.120.0/+esm";
const TESSERACT ="https://cdn.jsdelivr.net/npm/tesseract.js@7.0.0/dist/tesseract.esm.min.js";
const BARCODE_FALLBACK = "https://cdn.jsdelivr.net/npm/barcode-detector@3.2.5/+esm";

// Phone photos are huge and keep their rotation in EXIF. Drawing onto a canvas applies the
// rotation and shrinks the image; without it OCR reads sideways text, slowly.
// A receipt is long and narrow, so the short side gets its own limit: capping only the long side
// would shrink the text on a long receipt until it is unreadable.
async function photo(inputId, maxLong = 2400, maxShort = maxLong) {
  const input = document.getElementById(inputId);
  const file = input.files[0];
  input.value = ""; // so taking another photo always fires "change"
  const bitmap = await createImageBitmap(file);
  const scale = Math.min(1, maxLong / Math.max(bitmap.width, bitmap.height), maxShort / Math.min(bitmap.width, bitmap.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(bitmap.width * scale);
  canvas.height = Math.round(bitmap.height * scale);
  canvas.getContext("2d").drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  return canvas;
}

// Receipts are photographed in kitchens: shadows, creases, a yellow lamp. The text reader picks one
// brightness cut-off for the whole photo, so the shaded half comes out black. Dividing every pixel by
// the average brightness around it makes the paper evenly white and leaves the print dark.
function flatten(canvas) {
  const ctx = canvas.getContext("2d");
  const { width: w, height: h } = canvas;
  const image = ctx.getImageData(0, 0, w, h);
  const px = image.data;
  const gray = new Uint8Array(w * h);
  // sums[y][x] = total brightness above and left of (x, y): any rectangle's average in four lookups.
  const row = w + 1;
  const sums = new Uint32Array(row * (h + 1));
  for (let y = 0; y < h; y++) {
    let line = 0;
    for (let x = 0; x < w; x++) {
      const i = y * w + x;
      line += gray[i] = (px[i * 4] * 77 + px[i * 4 + 1] * 150 + px[i * 4 + 2] * 29) >> 8;
      sums[(y + 1) * row + x + 1] = sums[y * row + x + 1] + line;
    }
  }
  const reach = Math.round(Math.min(w, h) / 16); // wide enough to span several letters
  for (let y = 0; y < h; y++) {
    const top = Math.max(0, y - reach), bottom = Math.min(h, y + reach + 1);
    for (let x = 0; x < w; x++) {
      const left = Math.max(0, x - reach), right = Math.min(w, x + reach + 1);
      const total = sums[bottom * row + right] - sums[top * row + right] - sums[bottom * row + left] + sums[top * row + left];
      const around = total / ((right - left) * (bottom - top));
      const i = (y * w + x) * 4;
      // 0.9: paper that is slightly darker than its surroundings still becomes pure white.
      px[i] = px[i + 1] = px[i + 2] = Math.min(255, (gray[y * w + x] * 255) / (around * 0.9 + 1));
    }
  }
  ctx.putImageData(image, 0, 0);
}

/** Photo in the given file input -> recognised text. Runs on the device. */
export async function ocr(inputId) {
  const image = await photo(inputId, 4000, 1600);
  flatten(image);
  const { default: Tesseract } = await import(TESSERACT);
  const worker = await Tesseract.createWorker("dan");
  try {
    // Mode 6 = one block of text, read row by row. The default hunts for columns: on a receipt it
    // treats the prices as a second column and drops them or lists them apart from their labels.
    await worker.setParameters({ tessedit_pageseg_mode: "6" });
    return (await worker.recognize(image)).data.text;
  } finally {
    await worker.terminate();
  }
}

/** Photo in the given file input -> barcode contents, or "" if none is visible. */
export async function barcode(inputId) {
  const image = await photo(inputId);
  // Built into Chrome on Android; iPhones need the fallback.
  const Detector = globalThis.BarcodeDetector ?? (await import(BARCODE_FALLBACK)).BarcodeDetector;
  const codes = await new Detector().detect(image);
  return codes[0]?.rawValue ?? "";
}

/** Product barcode (digits only, checked by the caller) -> Open Food Facts JSON text. */
export async function lookup(code) {
  const res = await fetch(`https://world.openfoodfacts.org/api/v2/product/${code}.json?fields=product_name,brands,quantity`);
  return res.text();
}

// ---- Supabase: accounts and the database -------------------------------------------------

let db; // Promise of the Supabase client, set by connect().

// What came after "#" when the page opened. The link in a password-reset email leads back here
// with "type=recovery" in it, or with "error_description" if the link is used up or too old.
// Read at once, because Supabase empties it when it has signed the person in.
const arrived = new URLSearchParams(location.hash.slice(1));

export function recovering() {
  return arrived.get("type") === "recovery";
}

export function connect(url, key) {
  db = import(SUPABASE).then(({ createClient }) => createClient(url, key));
}

// Supabase answers { data, error }. Pass the data on as JSON text; turn an error into a thrown Error.
function unwrap({ data, error }) {
  if (error) throw new Error(error.message);
  return JSON.stringify(data ?? null);
}

const who = (session) =>
  JSON.stringify(session && { id: session.user.id, name: session.user.user_metadata?.name || session.user.email });

/** The signed-in user as JSON {id, name}, or "null". The session is kept on the device between visits. */
export async function session() {
  const { data, error } = await (await db).auth.getSession();
  if (error) throw new Error(error.message);
  if (!data.session && arrived.get("error_description")) {
    throw new Error(`${arrived.get("error_description")}. Ask for a new password email and use its link once.`);
  }
  return who(data.session);
}

/** Emails a link that signs the person in so they can pick a new password. Sent by Supabase. */
export async function reset_password(email) {
  const redirectTo = location.origin + location.pathname;
  return unwrap(await (await db).auth.resetPasswordForEmail(email, { redirectTo }));
}

/** Changes the signed-in person's password. */
export async function set_password(password) {
  const { error } = await (await db).auth.updateUser({ password });
  if (error) throw new Error(error.message);
  return "null";
}

/** Signs in; with a name, creates the account instead. Returns the user like session(). */
export async function login(email, password, name) {
  const { auth } = await db;
  const { data, error } = name
    ? await auth.signUp({ email, password, options: { data: { name } } })
    : await auth.signInWithPassword({ email, password });
  if (error) throw new Error(error.message);
  if (!data.session) {
    throw new Error("Supabase is still set to confirm email addresses, so the account cannot be used yet. Turn off “Confirm email” in the Supabase dashboard.");
  }
  return who(data.session);
}

/** Signs out on this device only. */
export async function logout() {
  return unwrap(await (await db).auth.signOut({ scope: "local" }));
}

/** Every group this account may see, with its people, expenses and monthly payments nested inside. */
export async function load() {
  const client = await db;
  // First record the monthly payments that have fallen due since the last visit.
  unwrap(await client.rpc("post_recurring"));
  // The !..._fkey part names the exact link to follow, since expenses point at both groups and members.
  const query = client
    .from("groups")
    .select("*, members!members_group_id_fkey(*), expenses!expenses_group_id_fkey(*), recurring!recurring_group_id_fkey(*), budgets!budgets_group_id_fkey(*)");
  return unwrap(await query.order("created_at").order("seq", { referencedTable: "members" }));
}

export async function rpc(fn, args) {
  return unwrap(await (await db).rpc(fn, JSON.parse(args)));
}

export async function insert(table, row) {
  return unwrap(await (await db).from(table).insert(JSON.parse(row)));
}

export async function update(table, id, row) {
  return unwrap(await (await db).from(table).update(JSON.parse(row)).eq("id", id));
}

export async function remove(table, id) {
  return unwrap(await (await db).from(table).delete().eq("id", id));
}

export function copy(text) {
  return navigator.clipboard.writeText(text);
}

/** Hands the text to the browser as a file to save. */
export function download(name, text) {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([text], { type: "text/csv;charset=utf-8" }));
  link.download = name;
  link.click();
  // Not revoked at once: Safari reads the file a moment after the click.
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
}
