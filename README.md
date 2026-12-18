# CoinSpender

Track your spending by category and split shared costs with a household (everyday) or for an occasion (a trip, a dinner). Scan a receipt or a barcode with the phone camera to fill in an expense. Built for Denmark: amounts in kr, Danish receipts, Danish store names.

Written in Rust ([Leptos](https://leptos.dev)), compiled to WebAssembly, and installed on a phone as a web app, so one build runs on both iPhone and Android. Accounts and data live in [Supabase](https://supabase.com).

## Set up Supabase (once)

1. Put the project URL and the **publishable** key in `.env` (`SUPABASE_URL`, `SUPABASE_ANON_KEY`). Never the secret key: everything in the app is public.
2. In the dashboard, open **SQL Editor**, paste `supabase/schema.sql` and run it. Then do the same with `supabase/schema_2_monthly_payments.sql`, `supabase/schema_3_editing_budgets_people.sql` and `supabase/schema_4_jobs.sql`, in that order. (If the app was already set up, run only the files you have not run yet, and do it before publishing the new version: the app will not load without files 2 and 3, and the Budget page will not work without file 4. The older app keeps working once they are in place.)
3. In **Authentication → Sign In / Providers → Email**, switch **Confirm email** off. With it on nobody can finish signing up.
4. For **Forgot password** to work:
   - In **Authentication → URL Configuration**, set **Site URL** to the address the app is published at (for example `https://<user>.github.io/CoinSpender/`) and add the same address under **Redirect URLs**. Without it the link in the email leads nowhere.
   - In **Authentication → Emails → SMTP Settings**, connect a mail service (Resend, Brevo and similar have free plans). Supabase's built-in mailer only delivers to the email addresses of your own Supabase team; everyone else gets "Email address not authorized".

## Run it

```sh
rustup target add wasm32-unknown-unknown   # once
trunk serve                                # http://127.0.0.1:8080, rebuilds on save
cargo test                                 # money maths, tax, receipt parsing, hours and the timesheet
```

[Trunk](https://trunkrs.dev) is the build tool. If `trunk serve` fails with "Access denied", the repo is inside a OneDrive folder and OneDrive is locking the output: move the repo out of OneDrive, or add `--dist <a folder outside OneDrive>`.

The database access rules have their own tests. Run these six files in order on a throwaway Postgres (never on the real project): `supabase/tests/00_local_auth_stub.sql`, `supabase/schema.sql`, `supabase/schema_2_monthly_payments.sql`, `supabase/schema_3_editing_budgets_people.sql`, `supabase/schema_4_jobs.sql`, `supabase/tests/01_access_rules.sql`. Re-run them whenever a schema file changes.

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

## The menu

Five entries at the bottom of every screen: **Dashboard** (the overview, with the latest entries at the top), **Add** (pick a space and its expense form opens, or make a new household or occasion), **Budget**, **Skat** and **Profile** (your name, a new password, sign out).

## Budget

Your jobs, the hours you work on them and what they pay, before tax. Jobs and hours are private to your account: nobody you share a space with sees them.

- **A job** has a name, the pay for an hour, and the day of the month its pay period starts: 1 for calendar months, 21 for a period from the 21st to the 20th.
- **Log work** with a date, from, to and the unpaid break. A stop before the start means the shift ended the next day. After adding, the form stays filled in, so a month of similar shifts is quick to type.
- **Month by month.** Work counts in the month it is paid: with a period from the 21st to the 20th, work from 21 November to 20 December is December's pay. The top of the page shows this month's estimate and the last six months.
- **Each job** lists its work between two dates. They start at the pay period that ends this month (the 21st of last month to the 20th of this one, for such a job); change them by hand or step a period at a time with **Earlier** and **Later**.
- **Save timesheet (Excel)**, on a job with "Monthly timesheet in Excel" ticked, saves the employer's timesheet form as an .xlsx file filled in with the work between the two dates: name, employee number and department in the heading, then a line per weekday with date, from and to, break and hours. Hours are rounded to quarters per day, as the form asks. Two stretches of work on one day become one line, with the gap between them as break. A period that touches six weeks gets a sixth block of lines. The form is one employer's (its layout, its styles in `src/timesheet_styles.xml` and its footer text in `src/timesheet.rs`); for another form, change those two files.

## Skat

An estimate of a wage earner's Danish income tax, from figures you give it. Nothing is fetched from Skat: there is no way for a private app to read TastSelv.

- **Your forskudsopgørelse.** Type the figures in, or on skat.dk open the forskudsopgørelse, print it, choose "Save as PDF" and pick that file under **Import from Skat**. The import only fills in the form: check each figure. It looks for Skat's field numbers (201, 417, 439, 458, 481, 483, 489) and a few names. It has been tried on a stand-in PDF, not on a real forskudsopgørelse; if yours reads wrong, adjust `FIELDS` in `src/tax.rs`.
- **Tax for the year.** AM-bidrag and income tax. Compare it with the tax printed on the forskudsopgørelse.
- **Tidlig årsopgørelse.** Give the year-to-date pay and A-skat from the latest payslip and the month it is for. Both are stretched to twelve months, so a bonus early in the year overstates the result. It shows roughly what you owe or get back.
- **Ways to improve it.** Pay that is heading somewhere else than the forskudsopgørelse says, a commute worth more kørselsfradrag than is entered, no fagforening, a-kasse or interest entered, and income above the mellemskat limit.

The figures are kept on the phone only, per account, and are not sent anywhere. The PDF is read on the phone.

Not covered: a spouse's unused allowances, shares, own business, property, deductible pension payments, and the extra allowances for seniors and single parents. The rates for each year are in `RATES` in `src/tax.rs` (2026 and 2027, from Skatteministeriet's tables as of December 2026). Add a year there when it is published.

## Monthly payments

For rent, subscriptions and the like: add the expense once, tick **Repeat every month**, and pick the date of the first payment. From then on it is recorded as an ordinary expense on that day each month (the last day, in a month too short to have it), the next time anyone in the group opens the app. Stopping one keeps what is already recorded, and so does changing one: a new amount applies from the next payment.

There is no link to the bank or to Betalingsservice. Betalingsservice has no way for a private person's app to read their agreements, and reading bank transactions needs a licensed open-banking provider, a server that keeps its secret key, and a fresh MitID approval at regular intervals.

## Where things are

| File | What it does |
| --- | --- |
| `supabase/schema.sql` | Tables, who may see and change what, and the invite functions. |
| `supabase/schema_2_monthly_payments.sql` | Monthly payments and the function that records them when they fall due. |
| `supabase/schema_3_editing_budgets_people.sql` | Editing, uneven splits, budgets, MobilePay numbers, and removing or leaving. |
| `supabase/schema_4_jobs.sql` | Jobs and the work logged on them, visible to their own account only. |
| `logo.svg`, `icon.png` | The logo. `icon.png` is the same drawing with square corners, for the home screen. |
| `src/model.rs` | Groups, expenses, splitting, who-pays-whom, currency conversion, search, CSV; jobs, hours, pay periods and counting with dates. Amounts are whole øre, never floats. |
| `src/timesheet.rs`, `src/timesheet_styles.xml` | The monthly timesheet as an Excel file: the sheet's rows, and the zip file an .xlsx is. The styles are the employer's form's own. |
| `src/scan.rs` | Finds the store, total and date in receipt text; reads the product lookup answer. Add stores to `STORES` here. |
| `src/tax.rs` | Income tax for a year, the advice on a forskudsopgørelse, and finding the figures in one saved from skat.dk. |
| `src/main.rs` | The screens: the overview, a group's page, the menu, Budget, Skat, the profile, sign-in and joining. |
| `src/glue.js` | The only JavaScript: the Supabase client, the live camera or a photo to text ([Tesseract.js](https://github.com/naptha/tesseract.js), Danish; the photo is first evened out so shadows do not hide the print) and to a barcode number, and PDF to text ([PDF.js](https://mozilla.github.io/pdf.js/)). |
| `build.rs` | Copies the two Supabase values from `.env` into the app at build time. |
| `sw.js`, `manifest.json` | Make the app installable. |

## Good to know

- **It needs a connection.** The app opens offline, but loading and saving go to Supabase.
- **Other people's changes appear when you come back to the app** or change something yourself, not instantly.
- **Scanning is live.** "Scan receipt" and "Scan barcode" open the camera and read by themselves, with no photo to take. A receipt counts as read when the same total comes out twice in a row. The app then asks whether the product or the total is right; only a yes puts it in the form, and you still tap Add expense, because text recognition does misread digits. "Take a photo instead" is there for a long receipt (a photo is sharper than the live picture) or when the camera is refused.
- **Receipt scanning runs on the phone.** Neither the camera picture nor a photo is uploaded.
- **Barcode lookup** sends the barcode number to [Open Food Facts](https://world.openfoodfacts.org), a free product database. It knows the product, not the price.
