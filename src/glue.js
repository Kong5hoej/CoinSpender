// The only JavaScript in the app: thin wrappers over browser APIs. All logic lives in Rust.
// Versions are pinned on purpose: these libraries run inside the app, next to the user's data.
const SUPABASE = "https://cdn.jsdelivr.net/npm/@supabase/supabase-js@2.120.0/+esm";
const TESSERACT ="https://cdn.jsdelivr.net/npm/tesseract.js@7.0.0/dist/tesseract.esm.min.js";
const BARCODE_FALLBACK = "https://cdn.jsdelivr.net/npm/barcode-detector@3.2.5/+esm";
const PDFJS = "https://cdn.jsdelivr.net/npm/pdfjs-dist@4.10.38/build/pdf.min.mjs";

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

let reader; // Promise of the text reader. Kept until camera_stop(): starting one takes seconds, and the camera reads many pictures.

// Picture -> recognised text. Runs on the device.
async function read(image) {
  flatten(image);
  reader ??= import(TESSERACT).then(async ({ default: Tesseract }) => {
    const worker = await Tesseract.createWorker("dan");
    // Mode 6 = one block of text, read row by row. The default hunts for columns: on a receipt it
    // treats the prices as a second column and drops them or lists them apart from their labels.
    await worker.setParameters({ tessedit_pageseg_mode: "6" });
    return worker;
  });
  return (await (await reader).recognize(image)).data.text;
}

// Picture -> barcode contents, or "" if none is visible.
async function detect(image) {
  // Built into Chrome on Android; iPhones need the fallback.
  const Detector = globalThis.BarcodeDetector ?? (await import(BARCODE_FALLBACK)).BarcodeDetector;
  const codes = await new Detector().detect(image);
  return codes[0]?.rawValue ?? "";
}

/** Photo in the given file input -> recognised text. Call camera_stop() afterwards. */
export async function ocr(inputId) {
  return read(await photo(inputId, 4000, 1600));
}

/** Photo in the given file input -> barcode contents, or "" if none is visible. */
export async function barcode(inputId) {
  return detect(await photo(inputId));
}

// ---- The live camera ---------------------------------------------------------------------

let stream; // The camera, while the scanner looks through it.
let opened = 0; // Counts starts and stops, so a camera that arrives after the scanner was closed is switched off again.

/** Shows the back camera in the given <video>. Throws if the person or the browser refuses. */
export async function camera_start(videoId) {
  camera_stop();
  const mine = opened;
  const camera = await navigator.mediaDevices.getUserMedia({
    audio: false,
    // Full HD: the small print on a receipt is unreadable in the default 640 x 480.
    video: { facingMode: "environment", width: { ideal: 1920 }, height: { ideal: 1080 } },
  });
  if (mine !== opened) return camera.getTracks().forEach((track) => track.stop());
  stream = camera;
  const video = document.getElementById(videoId);
  video.srcObject = stream;
  await video.play();
}

/** Camera off and text reader shut down. Fine to call when neither is running. */
export function camera_stop() {
  opened++;
  stream?.getTracks().forEach((track) => track.stop());
  stream = undefined;
  reader?.then((worker) => worker.terminate(), () => {});
  reader = undefined;
}

// The camera picture a moment from now, or null when the camera is off. The pause keeps the
// phone from checking pictures faster than anyone can aim.
async function frame(videoId) {
  await new Promise((done) => setTimeout(done, 250));
  const video = document.getElementById(videoId);
  if (!stream || !video?.videoWidth) return null;
  const canvas = document.createElement("canvas");
  canvas.width = video.videoWidth;
  canvas.height = video.videoHeight;
  canvas.getContext("2d").drawImage(video, 0, 0);
  return canvas;
}

/** The barcode the camera sees right now, or "". */
export async function frame_barcode(videoId) {
  const image = await frame(videoId);
  return image ? detect(image) : "";
}

/** The text the camera sees right now, or "". */
export async function frame_text(videoId) {
  const image = await frame(videoId);
  return image ? read(image) : "";
}

/** Product barcode (digits only, checked by the caller) -> Open Food Facts JSON text. */
export async function lookup(code) {
  const res = await fetch(`https://world.openfoodfacts.org/api/v2/product/${code}.json?fields=product_name,brands,quantity`);
  return res.text();
}

// A PDF stores a label and its amount as separate pieces with a position each.
// Pieces at the same height become one line, read left to right.
function lines(items) {
  const pieces = items.filter((item) => item.str.trim()).map((item) => ({ text: item.str, x: item.transform[4], y: item.transform[5] }));
  pieces.sort((a, b) => b.y - a.y);
  const rows = [];
  for (const piece of pieces) {
    const row = rows.at(-1);
    if (row && Math.abs(row[0].y - piece.y) <= 3) row.push(piece);
    else rows.push([piece]);
  }
  return rows.map((row) => row.sort((a, b) => a.x - b.x).map((piece) => piece.text).join(" "));
}

/** PDF (or plain text file) in the given file input -> its text, line by line. Runs on the device; the file is not uploaded. */
export async function pdf_text(inputId) {
  const input = document.getElementById(inputId);
  const file = input.files[0];
  input.value = ""; // so picking the same file again fires "change"
  if (file.type.startsWith("text/")) return file.text();
  const pdfjs = await import(PDFJS);
  pdfjs.GlobalWorkerOptions.workerSrc = PDFJS.replace("pdf.min", "pdf.worker.min");
  const pdf = await pdfjs.getDocument({ data: await file.arrayBuffer() }).promise;
  const text = [];
  for (let n = 1; n <= pdf.numPages; n++) {
    text.push(...lines((await (await pdf.getPage(n)).getTextContent()).items));
  }
  return text.join("\n");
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

/**
 * Everything the account may see, as { groups, jobs, jobs_error }: every group with its people, expenses
 * and monthly payments nested inside, and the account's own jobs with the work logged on them.
 */
export async function load() {
  const client = await db;
  // First record the monthly payments that have fallen due since the last visit.
  unwrap(await client.rpc("post_recurring"));
  // The !..._fkey part names the exact link to follow, since expenses point at both groups and members.
  const groups = client
    .from("groups")
    .select("*, members!members_group_id_fkey(*), expenses!expenses_group_id_fkey(*), recurring!recurring_group_id_fkey(*), budgets!budgets_group_id_fkey(*)")
    .order("created_at")
    .order("seq", { referencedTable: "members" });
  const [found, jobs] = await Promise.all([groups, client.from("jobs").select("*, shifts(*)").order("created_at")]);
  // Jobs failing to load (supabase/schema_4_jobs.sql not run yet) must not take the expenses down with them.
  return `{"groups":${unwrap(found)},"jobs":${JSON.stringify(jobs.data ?? [])},"jobs_error":${JSON.stringify(jobs.error?.message ?? "")}}`;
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

/** Hands text, or the bytes of a file of the given media type, to the browser as a file to save. */
export function download(name, data, type = "text/csv;charset=utf-8") {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([data], { type }));
  link.download = name;
  link.click();
  // Not revoked at once: Safari reads the file a moment after the click.
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
}
