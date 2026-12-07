# CoinSpender

Track your spending by category and split shared costs with a household (everyday) or for an occasion (a trip, a dinner). Scan a receipt or a barcode with the phone camera to fill in an expense. Built for Denmark: amounts in kr, Danish receipts, Danish store names.

Written in Rust ([Leptos](https://leptos.dev)), compiled to WebAssembly, and installed on a phone as a web app, so one build runs on both iPhone and Android. Accounts and data live in [Supabase](https://supabase.com).

## Set up Supabase (once)

1. Put the project URL and the **publishable** key in `.env` (`SUPABASE_URL`, `SUPABASE_ANON_KEY`). Never the secret key: everything in the app is public.
2. In the dashboard, open **SQL Editor**, paste `supabase/schema.sql` and run it. Then do the same with `supabase/schema_2_monthly_payments.sql` and `supabase/schema_3_editing_budgets_people.sql`, in that order. (If the app was already set up, run only the files you have not run yet, and do it before publishing the new version: the app will not load without them. The older app keeps working once they are in place.)
3. In **Authentication → Sign In / Providers → Email**, switch **Confirm email** off. With it on nobody can finish signing up.
4. For **Forgot password** to work:
   - In **Authentication → URL Configuration**, set **Site URL** to the address the app is published at (for example `https://<user>.github.io/CoinSpender/`) and add the same address under **Redirect URLs**. Without it the link in the email leads nowhere.
   - In **Authentication → Emails → SMTP Settings**, connect a mail service (Resend, Brevo and similar have free plans). Supabase's built-in mailer only delivers to the email addresses of your own Supabase team; everyone else gets "Email address not authorized".

## Run it

```sh
rustup target add wasm32-unknown-unknown   # once
trunk serve                                # http://127.0.0.1:8080, rebuilds on save
cargo test                                 # money maths and receipt parsing
```

[Trunk](https://trunkrs.dev) is the build tool. If `trunk serve` fails with "Access denied", the repo is inside a OneDrive folder and OneDrive is locking the output: move the repo out of OneDrive, or add `--dist <a folder outside OneDrive>`.

The database access rules have their own tests. Run these five files in order on a throwaway Postgres (never on the real project): `supabase/tests/00_local_auth_stub.sql`, `supabase/schema.sql`, `supabase/schema_2_monthly_payments.sql`, `supabase/schema_3_editing_budgets_people.sql`, `supabase/tests/01_access_rules.sql`. Re-run them whenever a schema file changes.

## Put it on a phone

1. Push to GitHub. Under **Settings → Secrets and variables → Actions → Variables**, add `SUPABASE_URL` and `SUPABASE_ANON_KEY`.
2. Set **Settings → Pages → Source** to **GitHub Actions**. Every push to `main` then tests, builds and publishes the app (`.github/workflows/pages.yml`).
3. Open the published address on the phone and choose **Add to Home Screen** (Safari: Share menu; Chrome: ⋮ menu).

The camera features need the `https://` address; they will not work from a plain `http://` address on your local network.

## How sharing works

- Everyone has an account (email and password). The only email the app ever causes is the one behind **Forgot password** on the sign-in screen: it holds a link that opens the app and asks for a new password. It needs step 4 of the Supabase setup; until then, set a new password for the user in the Supabase dashboard.
- A group has an invite link. Whoever opens it and signs in can join, either as a person already listed in the group or under their own name. Send it privately.
- "Replace link" makes the old link stop working. Someone who has already joined stays in.
- People can be in a group without an account. They just cannot see it until they join.
- Under **People** in a group, anyone in it can rename a person, add their MobilePay number, and remove a person who has not joined and is in no expenses. Someone who has joined can leave, or be removed by the person who created the group; if they are part of recorded expenses their name stays so the balances still add up, and only their access goes.
- Only the person who created a group can delete it, and they cannot leave it.
- To remove an account, use the Supabase dashboard: first delete the groups that person created (Table Editor → `groups`, column `created_by`), then the user (Authentication → Users). Supabase refuses to delete a user who still owns groups, so nobody's shared expenses vanish by accident.
- Anyone who finds the app's address can create an account (they see nothing of yours). Once your people have signed up you can switch new sign-ups off under Authentication → Sign In / Providers.

## Splitting, budgets and the rest

- **Change an entry** with the pencil next to it. A repayment ("Mark paid") is not changed, only deleted.
- **Uneven splits.** Under "Split between", choose **By shares** (2 to 1, or 60 to 40) or **By exact amounts**. A split by shares stays filled in for the next expense.
- **Settling up with MobilePay.** When the person to be paid has a MobilePay number under People, "Open MobilePay" tries to open MobilePay with the number and amount filled in, and "Copy number" puts the number on the clipboard to paste there. MobilePay documents no link for paying a private person, so "Open MobilePay" uses an older, unofficial one that may do nothing on some phones. The app cannot see the payment either way: tap "Mark paid" afterwards.
- **Budgets.** Per category, per space: for a month, or for the whole of an occasion. The category's bar fills towards the budget and turns red past it.
- **Another currency**, in an occasion: type the currency (EUR) and what one unit costs in kr. The expense is stored in kr with the original amount added to its name. The currency and rate are remembered on that phone for that occasion.
- **Search** the expenses of a space by store, category, payer, date or month name. **Save as CSV** gives a file that opens in Excel.
- **The year, month by month**, on the overview: one row per category with a column per month.

## Monthly payments

For rent, subscriptions and the like: add the expense once, tick **Repeat every month**, and pick the date of the first payment. From then on it is recorded as an ordinary expense on that day each month (the last day, in a month too short to have it), the next time anyone in the group opens the app. Stopping one keeps what is already recorded, and so does changing one: a new amount applies from the next payment.

There is no link to the bank or to Betalingsservice. Betalingsservice has no way for a private person's app to read their agreements, and reading bank transactions needs a licensed open-banking provider, a server that keeps its secret key, and a fresh MitID approval at regular intervals.

## Where things are

| File | What it does |
| --- | --- |
| `supabase/schema.sql` | Tables, who may see and change what, and the invite functions. |
| `supabase/schema_2_monthly_payments.sql` | Monthly payments and the function that records them when they fall due. |
| `supabase/schema_3_editing_budgets_people.sql` | Editing, uneven splits, budgets, MobilePay numbers, and removing or leaving. |
| `logo.svg`, `icon.png` | The logo. `icon.png` is the same drawing with square corners, for the home screen. |
| `src/model.rs` | Groups, expenses, splitting, who-pays-whom, currency conversion, search, CSV. Amounts are whole øre, never floats. |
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
