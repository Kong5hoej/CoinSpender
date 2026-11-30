// The only JavaScript in the app: thin wrappers over browser APIs. All logic lives in Rust.
// Versions are pinned on purpose: these libraries run inside the app, next to the user's data.
const SUPABASE = "https://cdn.jsdelivr.net/npm/@supabase/supabase-js@2.120.0/+esm";
const TESSERACT ="https://cdn.jsdelivr.net/npm/tesseract.js@7.0.0/dist/tesseract.esm.min.js";
const BARCODE_FALLBACK = "https://cdn.jsdelivr.net/npm/barcode-detector@3.2.5/+esm";

// Phone photos are huge and keep their rotation in EXIF. Drawing onto a canvas applies the
// rotation and shrinks the image; without it OCR reads sideways text, slowly.
async function photo(inputId, maxSide = 2400) {
  const input = document.getElementById(inputId);
  const file = input.files[0];
  input.value = ""; // so taking another photo always fires "change"
  const bitmap = await createImageBitmap(file);
  const scale = Math.min(1, maxSide / Math.max(bitmap.width, bitmap.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(bitmap.width * scale);
  canvas.height = Math.round(bitmap.height * scale);
  canvas.getContext("2d").drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  return canvas;
}

/** Photo in the given file input -> recognised text. Runs on the device. */
export async function ocr(inputId) {
  const image = await photo(inputId);
  const { default: Tesseract } = await import(TESSERACT);
  const worker = await Tesseract.createWorker("dan");
  try {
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
  return who(data.session);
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

/** Every group this account may see, with its people and expenses nested inside. */
export async function load() {
  // The !..._fkey part names the exact link to follow, since expenses point at both groups and members.
  const query = (await db).from("groups").select("*, members!members_group_id_fkey(*), expenses!expenses_group_id_fkey(*)");
  return unwrap(await query.order("created_at").order("seq", { referencedTable: "members" }));
}

export async function rpc(fn, args) {
  return unwrap(await (await db).rpc(fn, JSON.parse(args)));
}

export async function insert(table, row) {
  return unwrap(await (await db).from(table).insert(JSON.parse(row)));
}

export async function remove(table, id) {
  return unwrap(await (await db).from(table).delete().eq("id", id));
}

export function copy(text) {
  return navigator.clipboard.writeText(text);
}
