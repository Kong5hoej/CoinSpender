# CoinSpender

Track your spending by category and split shared costs with a household (everyday) or for an occasion (a trip, a dinner). Scan a receipt or a barcode with the phone camera to fill in an expense. Built for Denmark: amounts in kr, Danish receipts, Danish store names.

Written in Rust ([Leptos](https://leptos.dev)), compiled to WebAssembly, and installed on a phone as a web app, so one build runs on both iPhone and Android. Accounts and data live in [Supabase](https://supabase.com).

## Set up Supabase (once)

1. Put the project URL and the **publishable** key in `.env` (`SUPABASE_URL`, `SUPABASE_ANON_KEY`). Never the secret key: everything in the app is public.
2. In the dashboard, open **SQL Editor**, paste `supabase/schema.sql` and run it. Then do the same with `supabase/schema_2_monthly_payments.sql`. (If the app was already set up before monthly payments existed, run only the second file, and do it before publishing the new version: the app will not load without it.)
3. In **Authentication → Sign In / Providers → Email**, switch **Confirm email** off. The app sends no emails, so with it on nobody can finish signing up.

## Run it

```sh
rustup target add wasm32-unknown-unknown   # once
trunk serve                                # http://127.0.0.1:8080, rebuilds on save
cargo test                                 # money maths and receipt parsing
```

[Trunk](https://trunkrs.dev) is the build tool. If `trunk serve` fails with "Access denied", the repo is inside a OneDrive folder and OneDrive is locking the output: move the repo out of OneDrive, or add `--dist <a folder outside OneDrive>`.

The database access rules have their own tests. Run these four files in order on a throwaway Postgres (never on the real project): `supabase/tests/00_local_auth_stub.sql`, `supabase/schema.sql`, `supabase/schema_2_monthly_payments.sql`, `supabase/tests/01_access_rules.sql`. Re-run them whenever a schema file changes.

## Put it on a phone

1. Push to GitHub. Under **Settings → Secrets and variables → Actions → Variables**, add `SUPABASE_URL` and `SUPABASE_ANON_KEY`.
2. Set **Settings → Pages → Source** to **GitHub Actions**. Every push to `main` then tests, builds and publishes the app (`.github/workflows/pages.yml`).
3. Open the published address on the phone and choose **Add to Home Screen** (Safari: Share menu; Chrome: ⋮ menu).

The camera features need the `https://` address; they will not work from a plain `http://` address on your local network.

## How sharing works

- Everyone has an account (email and password). No emails or text messages are ever sent, which also means a forgotten password cannot be reset from the app; set a new one for the user in the Supabase dashboard.
- A group has an invite link. Whoever opens it and signs in can join, either as a person already listed in the group or under their own name. Send it privately.
- "Replace link" makes the old link stop working. Someone who has already joined stays in.
- People can be in a group without an account. They just cannot see it until they join.
- Only the person who created a group can delete it.
- To remove an account, use the Supabase dashboard: first delete the groups that person created (Table Editor → `groups`, column `created_by`), then the user (Authentication → Users). Supabase refuses to delete a user who still owns groups, so nobody's shared expenses vanish by accident.
- Anyone who finds the app's address can create an account (they see nothing of yours). Once your people have signed up you can switch new sign-ups off under Authentication → Sign In / Providers.

## Monthly payments

For rent, subscriptions and the like: add the expense once, tick **Repeat every month**, and pick the date of the first payment. From then on it is recorded as an ordinary expense on that day each month (the last day, in a month too short to have it), the next time anyone in the group opens the app. Stopping one keeps what is already recorded.

There is no link to the bank or to Betalingsservice. Betalingsservice has no way for a private person's app to read their agreements, and reading bank transactions needs a licensed open-banking provider, a server that keeps its secret key, and a fresh MitID approval at regular intervals.

## Where things are

| File | What it does |
| --- | --- |
| `supabase/schema.sql` | Tables, who may see and change what, and the invite functions. |
| `supabase/schema_2_monthly_payments.sql` | Monthly payments and the function that records them when they fall due. |
| `logo.svg`, `icon.png` | The logo. `icon.png` is the same drawing with square corners, for the home screen. |
| `src/model.rs` | Groups, expenses, equal splitting, who-pays-whom. Amounts are whole øre, never floats. |
| `src/scan.rs` | Finds the store, total and date in receipt text; reads the product lookup answer. Add stores to `STORES` here. |
| `src/main.rs` | The screens: the overview, a group's page, sign-in and joining. |
| `src/glue.js` | The only JavaScript: the Supabase client, camera photo to text ([Tesseract.js](https://github.com/naptha/tesseract.js), Danish; the photo is first evened out so shadows do not hide the print) and to a barcode number. |
| `build.rs` | Copies the two Supabase values from `.env` into the app at build time. |
| `sw.js`, `manifest.json` | Make the app installable. |

## Good to know

- **It needs a connection.** The app opens offline, but loading and saving go to Supabase.
- **Other people's changes appear when you come back to the app** or change something yourself, not instantly.
- **Receipt scanning runs on the phone.** The photo is not uploaded. A scan fills in the form and you confirm it, because text recognition does misread digits.
- **Barcode lookup** sends the barcode number to [Open Food Facts](https://world.openfoodfacts.org), a free product database. It knows the product, not the price.
