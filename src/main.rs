mod model;
mod scan;
mod tax;

use leptos::prelude::*;
use leptos::{ev, task::spawn_local};
use model::*;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::future::Future;
use wasm_bindgen::prelude::*;

// See glue.js for why this part is JavaScript. Everything returns JSON text or throws an Error.
#[wasm_bindgen(module = "/src/glue.js")]
extern "C" {
    fn connect(url: &str, key: &str);
    #[wasm_bindgen(catch)]
    async fn session() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn login(email: &str, password: &str, name: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn logout() -> Result<JsValue, JsValue>;
    /// True if the page was opened from a password-reset email.
    fn recovering() -> bool;
    #[wasm_bindgen(catch)]
    async fn reset_password(email: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn set_password(password: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn load() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn rpc(function: &str, args: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn insert(table: &str, row: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn update(table: &str, id: &str, row: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn remove(table: &str, id: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn copy(text: &str) -> Result<JsValue, JsValue>;
    fn download(name: &str, text: &str);

    // The live camera: on, off, and what it sees right now as barcode digits / OCR text.
    #[wasm_bindgen(catch)]
    async fn camera_start(video_id: &str) -> Result<JsValue, JsValue>;
    fn camera_stop();
    #[wasm_bindgen(catch)]
    async fn frame_barcode(video_id: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn frame_text(video_id: &str) -> Result<JsValue, JsValue>;
    // Camera photo -> OCR text / barcode digits.
    #[wasm_bindgen(catch)]
    async fn ocr(input_id: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn barcode(input_id: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn lookup(code: &str) -> Result<JsValue, JsValue>;
    /// The text of the PDF picked in a file input.
    #[wasm_bindgen(catch)]
    async fn pdf_text(input_id: &str) -> Result<JsValue, JsValue>;
}

fn message(e: JsValue) -> String {
    let text = e.dyn_ref::<js_sys::Error>().map(|e| String::from(e.message())).unwrap_or_else(|| format!("{e:?}"));
    // Each browser words a dropped connection differently.
    if ["Failed to fetch", "NetworkError", "Load failed"].iter().any(|m| text.contains(m)) {
        "No connection. Check your internet and try again.".into()
    } else {
        text
    }
}

fn today() -> String {
    let d = js_sys::Date::new_0();
    format!("{:04}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date())
}

fn confirm(question: &str) -> bool {
    window().confirm_with_message(question).unwrap_or(false)
}

fn go(hash: &str) {
    let _ = window().location().set_hash(hash);
}

/// Kept on this device only. None when the browser refuses (private mode).
fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

#[derive(Clone, PartialEq, Deserialize)]
struct User {
    id: String,
    name: String,
}

/// App-wide state, handed to every screen.
#[derive(Clone, Copy)]
struct Ctx {
    user: RwSignal<Option<User>>,
    groups: RwSignal<Vec<Group>>,
    error: RwSignal<String>,
    busy: RwSignal<bool>,
}

impl Ctx {
    // shortcut: fetches everything after each change and when the app regains focus, instead of live sync.
    // Fine for a household's worth of data; switch to Supabase Realtime if people want instant updates.
    async fn reload(self) -> Result<(), String> {
        let json = load().await.map_err(message)?.as_string().unwrap_or_default();
        self.groups.set(serde_json::from_str(&json).map_err(|e| format!("Unexpected data from the server: {e}"))?);
        Ok(())
    }

    /// After a sign-in: load the account's data and make sure its Personal space exists.
    async fn enter(self, user_json: JsValue) -> Result<(), String> {
        let user = user_json.as_string().and_then(|j| serde_json::from_str::<Option<User>>(&j).ok().flatten());
        let Some(user) = user else { return Ok(()) };
        self.reload().await?;
        if !self.groups.with_untracked(|gs| gs.iter().any(|g| g.kind == Kind::Personal)) {
            let args = json!({ "group_name": "Personal", "group_kind": "personal", "my_name": user.name, "others": [] }).to_string();
            rpc("create_group", &args).await.map_err(message)?;
            self.reload().await?;
        }
        self.user.set(Some(user));
        Ok(())
    }

    /// Runs a change against the database, then reloads so the screen shows what was really saved.
    fn save<F>(self, change: F, then: impl FnOnce(JsValue) + 'static)
    where
        F: Future<Output = Result<JsValue, JsValue>> + 'static,
    {
        // A second tap while the first is still saving would record the same payment twice.
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        spawn_local(async move {
            let result = match change.await {
                Ok(value) => self.reload().await.map(|_| value),
                Err(e) => Err(message(e)),
            };
            self.busy.set(false);
            match result {
                Ok(value) => {
                    self.error.set(String::new());
                    then(value);
                }
                Err(e) => self.error.set(e),
            }
        });
    }
}

fn main() {
    console_error_panic_hook::set_once();
    connect(env!("SUPABASE_URL"), env!("SUPABASE_ANON_KEY"));
    mount_to_body(App);
}

#[derive(Clone, PartialEq)]
enum Screen {
    Loading,
    Login,
    NewPassword,
    Join(String),
    /// A space's page; true = arrived through "Add", so the expense form is open.
    Group(String, bool),
    /// Choosing the space to add a charge to.
    Add,
    Skat,
    Profile,
    Home,
}

#[component]
fn App() -> impl IntoView {
    let ctx = Ctx {
        user: RwSignal::new(None),
        groups: RwSignal::new(vec![]),
        error: RwSignal::new(String::new()),
        busy: RwSignal::new(false),
    };
    let ready = RwSignal::new(false);
    // Arrived from a password-reset email: already signed in by the link, and must now pick a password.
    let recovery = RwSignal::new(recovering());

    // The URL hash is the route: "#<group id>", "#join=<invite code>", "#add", "#add=<group id>", "#skat" or "#profile". It makes the phone's back
    // button work and lets an invite link survive the detour through the login screen.
    let hash = || window().location().hash().unwrap_or_default().trim_start_matches('#').to_string();
    let route = RwSignal::new(hash());
    window_event_listener(ev::hashchange, move |_| {
        // A complaint about one page should not follow the person to the next.
        ctx.error.set(String::new());
        route.set(hash());
    });
    window_event_listener(ev::focus, move |_| {
        if ctx.user.with_untracked(Option::is_some) {
            spawn_local(async move {
                let _ = ctx.reload().await;
            });
        }
    });

    spawn_local(async move {
        let result = match session().await {
            Ok(user) => ctx.enter(user).await,
            Err(e) => Err(message(e)),
        };
        ctx.error.set(result.err().unwrap_or_default());
        ready.set(true);
    });

    let screen = Memo::new(move |_| {
        if !ready.get() {
            return Screen::Loading;
        }
        if ctx.user.with(Option::is_none) {
            return Screen::Login;
        }
        if recovery.get() {
            return Screen::NewPassword;
        }
        let route = route.get();
        if let Some(code) = route.strip_prefix("join=") {
            return Screen::Join(code.to_string());
        }
        match route.as_str() {
            "skat" => return Screen::Skat,
            "profile" => return Screen::Profile,
            _ => {}
        }
        let adding = route == "add" || route.starts_with("add=");
        let id = ctx.groups.with(|gs| {
            let wanted = route.strip_prefix("add=").unwrap_or(&route);
            // With a single space there is nothing to choose between.
            let only = gs.first().filter(|_| route == "add" && gs.len() == 1);
            gs.iter().find(|g| g.id == wanted).or(only).map(|g| g.id.clone())
        });
        match id {
            Some(id) => Screen::Group(id, adding),
            None if adding => Screen::Add,
            None => Screen::Home,
        }
    });

    // The menu, on every screen of a signed-in person.
    let menu = move || {
        let here = match screen.get() {
            Screen::Home | Screen::Group(_, false) => "",
            Screen::Add | Screen::Group(_, true) => "add",
            Screen::Skat => "skat",
            Screen::Profile => "profile",
            _ => return None,
        };
        Some(view! {
            <nav class="menu" aria-label="Menu">
                {[("", "🏠", "Dashboard"), ("add", "➕", "Add"), ("skat", "🧾", "Skat"), ("profile", "👤", "Profile")].into_iter().map(|(to, ico, name)| view! {
                    <a href=format!("#{to}") aria-current=(to == here).then_some("page")><span aria-hidden="true">{ico}</span>{name}</a>
                }).collect_view()}
            </nav>
        })
    };

    view! {
        <main>
            <p class="error banner" role="alert">{move || ctx.error.get()}</p>
            {move || match screen.get() {
                Screen::Loading => view! { <p class="loading">"Loading…"</p> }.into_any(),
                Screen::Login => view! { <Login ctx joining=route.with_untracked(|r| r.starts_with("join=")) /> }.into_any(),
                Screen::NewPassword => view! { <NewPassword ctx recovery /> }.into_any(),
                Screen::Join(code) => view! { <Join ctx code /> }.into_any(),
                Screen::Group(id, adding) => view! { <GroupPage ctx id adding /> }.into_any(),
                Screen::Add => view! { <Add ctx /> }.into_any(),
                Screen::Skat => view! { <Skat ctx /> }.into_any(),
                Screen::Profile => view! { <Profile ctx /> }.into_any(),
                Screen::Home => view! { <Home ctx /> }.into_any(),
            }}
        </main>
        {menu}
    }
}

#[component]
fn Login(ctx: Ctx, joining: bool) -> impl IntoView {
    // Someone arriving through an invite link most likely has no account yet.
    let new_account = RwSignal::new(joining);
    let name = RwSignal::new(String::new());
    let email = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let info = RwSignal::new("");

    let forgot = move |_| {
        let email = email.get().trim().to_string();
        if email.is_empty() {
            return ctx.error.set("Type your email above first, then tap “Forgot password”.".into());
        }
        if ctx.busy.get() {
            return;
        }
        ctx.busy.set(true);
        spawn_local(async move {
            let result = reset_password(&email).await;
            ctx.busy.set(false);
            match result {
                Ok(_) => {
                    ctx.error.set(String::new());
                    info.set("If that address has an account, an email with a reset link is on its way. Open the link on this device.");
                }
                Err(e) => ctx.error.set(message(e)),
            }
        });
    };

    let submit = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        if ctx.busy.get() {
            return;
        }
        let name = if new_account.get() { name.get().trim().to_string() } else { String::new() };
        let (email, password) = (email.get().trim().to_string(), password.get());
        if email.is_empty() || password.is_empty() || (new_account.get() && name.is_empty()) {
            return ctx.error.set("Fill in every field.".into());
        }
        ctx.busy.set(true);
        spawn_local(async move {
            let result = match login(&email, &password, &name).await {
                Ok(user) => ctx.enter(user).await,
                Err(e) => Err(message(e)),
            };
            ctx.busy.set(false);
            ctx.error.set(result.err().unwrap_or_default());
        });
    };

    view! {
        <h1 class="brand"><img src="logo.svg" alt="" width="40" height="40" />"CoinSpender"</h1>
        <p class="tagline">"See where the money goes. Split what you share."</p>
        {joining.then(|| view! { <p>"You've been invited to share expenses. Sign in or create an account to join."</p> })}
        <form on:submit=submit>
            <h2>{move || if new_account.get() { "Create account" } else { "Sign in" }}</h2>
            <Show when=move || new_account.get()>
                <label>"Your name (what the others will see)"<input bind:value=name autocomplete="name" /></label>
            </Show>
            <label>"Email"<input type="email" bind:value=email autocomplete="email" /></label>
            <label>"Password"
                <input type="password" bind:value=password
                    minlength=move || if new_account.get() { "8" } else { "1" }
                    autocomplete=move || if new_account.get() { "new-password" } else { "current-password" } />
            </label>
            <button type="submit" disabled=move || ctx.busy.get()>
                {move || if new_account.get() { "Create account" } else { "Sign in" }}
            </button>
        </form>
        <button type="button" class="quiet" on:click=move |_| new_account.update(|n| *n = !*n)>
            {move || if new_account.get() { "I already have an account" } else { "Create a new account" }}
        </button>
        <Show when=move || !new_account.get()>
            <button type="button" class="quiet" disabled=move || ctx.busy.get() on:click=forgot>"Forgot password"</button>
        </Show>
        <p role="status">{move || info.get()}</p>
    }
}

#[component]
fn NewPassword(ctx: Ctx, recovery: RwSignal<bool>) -> impl IntoView {
    let password = RwSignal::new(String::new());
    let submit = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        let new = password.get();
        if new.chars().count() < 8 {
            return ctx.error.set("Pick a password of at least 8 characters.".into());
        }
        ctx.save(async move { set_password(&new).await }, move |_| recovery.set(false));
    };
    view! {
        <h1>"Choose a new password"</h1>
        <form on:submit=submit>
            <label>"New password"<input type="password" bind:value=password minlength="8" autocomplete="new-password" /></label>
            <button type="submit" disabled=move || ctx.busy.get()>"Save password"</button>
        </form>
        <button type="button" class="quiet" on:click=move |_| recovery.set(false)>"Not now"</button>
    }
}

/// Each space with this account's member id in it.
fn mine<'a>(groups: &'a [Group], user: &str) -> Vec<(&'a Group, &'a str)> {
    groups.iter().filter_map(|g| {
        let m = g.members.iter().find(|m| m.user_id.as_deref() == Some(user))?;
        Some((g, m.id.as_str()))
    }).collect()
}

/// What one member carries of a group's spending in a month, as (category, øre) per expense.
fn spent<'a>(g: &'a Group, member: &'a str, month: &'a str) -> impl Iterator<Item = (&'a str, i64)> {
    let in_month = move |e: &&Expense| !e.settlement && e.date.starts_with(month);
    g.expenses.iter().filter(in_month).map(move |e| (e.category.as_str(), share_of(e.ore, &e.split, &e.weights, member)))
}

/// One member's net position in a group: positive = gets money back.
fn balance_of(g: &Group, member: &str) -> i64 {
    let ids: Vec<String> = g.members.iter().map(|m| m.id.clone()).collect();
    let bal = balances(&ids, g.expenses.iter());
    ids.iter().position(|id| id == member).map_or(0, |i| bal[i])
}

/// One row per category with a bar, the biggest filling the width.
/// A category with a budget fills towards its budget instead, and shows even before anything is spent.
fn category_bars(mut sums: Vec<(String, i64)>, budgets: &[Budget]) -> impl IntoView {
    for b in budgets {
        if !sums.iter().any(|(category, _)| *category == b.category) {
            sums.push((b.category.clone(), 0));
        }
    }
    if sums.is_empty() {
        return view! { <p class="empty">"Nothing spent yet."</p> }.into_any();
    }
    let top = sums[0].1.max(1);
    view! {
        <ul class="list">
            {sums.into_iter().map(|(category, sum)| {
                let (amount, fill, over) = match budgets.iter().find(|b| b.category == category) {
                    Some(b) => (format!("{} of {}", fmt_amount(sum), fmt_kr(b.ore)), (sum * 100 / b.ore.max(1)).min(100), sum > b.ore),
                    None => (fmt_kr(sum), sum * 100 / top, false),
                };
                view! {
                    <li class="row">
                        <span class="ico" aria-hidden="true">{icon(&category)}</span>
                        <span class="grow">
                            <span class="row"><span>{category}</span><span class=if over { "num neg" } else { "num" }>{amount}</span></span>
                            <span class=if over { "bar over" } else { "bar" }><i style=format!("width:{fill}%")></i></span>
                        </span>
                    </li>
                }
            }).collect_view()}
        </ul>
    }.into_any()
}

#[component]
fn Home(ctx: Ctx) -> impl IntoView {
    let user = ctx.user.get_untracked();
    let my_id = StoredValue::new(user.as_ref().map(|u| u.id.clone()).unwrap_or_default());
    let me = StoredValue::new(user.map(|u| u.name).unwrap_or_default());
    let name = RwSignal::new(String::new());
    let others = RwSignal::new(String::new());
    let kind = RwSignal::new("household".to_string());
    let error = RwSignal::new("");

    let create = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        let (title, my_name) = (name.get().trim().to_string(), me.get_value());
        if title.is_empty() {
            return error.set("Give it a name.");
        }
        let mut people: Vec<String> = vec![];
        for p in others.get().split(',').map(str::trim).filter(|p| !p.is_empty() && *p != my_name) {
            if !people.iter().any(|x| x == p) {
                people.push(p.to_string());
            }
        }
        error.set("");
        let args = json!({ "group_name": title, "group_kind": kind.get(), "my_name": my_name, "others": people }).to_string();
        ctx.save(async move { rpc("create_group", &args).await }, move |_| {
            name.set(String::new());
            others.set(String::new());
        });
    };

    let overview = move || ctx.groups.with(|gs| {
        let month = today()[..7].to_string();
        // Every figure on this page is the account's own share.
        let mine = my_id.with_value(|id| mine(gs, id));
        let total = |month: &str| -> i64 { mine.iter().flat_map(|&(g, m)| spent(g, m, month)).map(|(_, ore)| ore).sum() };
        let months: Vec<String> = (-5..=0).map(|by| shift_month(&month, by)).collect();
        let totals: Vec<i64> = months.iter().map(|m| total(m)).collect();
        let peak = totals.iter().copied().max().unwrap_or(0).max(1);
        let categories = by_category(mine.iter().flat_map(|&(g, m)| spent(g, m, &month)));

        let net: Vec<i64> = mine.iter().map(|&(g, m)| balance_of(g, m)).collect();
        let owed: i64 = net.iter().filter(|b| **b > 0).sum();
        let owe: i64 = -net.iter().filter(|b| **b < 0).sum::<i64>();
        let sharing = mine.iter().any(|(g, _)| g.kind != Kind::Personal);
        let (owed_class, owe_class) = (if owed > 0 { "stat pos" } else { "stat" }, if owe > 0 { "stat neg" } else { "stat" });

        let mut fixed: Vec<(&Recurring, &str, i64)> =
            mine.iter().flat_map(|&(g, m)| g.recurring.iter().map(move |r| (r, g.name.as_str(), share_of(r.ore, &r.split, &r.weights, m)))).collect();
        fixed.sort_by(|a, b| a.0.next_due.cmp(&b.0.next_due));
        let fixed_sum: i64 = fixed.iter().map(|f| f.2).sum();

        let mut recent: Vec<(&Expense, &str)> =
            mine.iter().flat_map(|&(g, _)| g.expenses.iter().filter(|e| !e.settlement).map(move |e| (e, g.name.as_str()))).collect();
        recent.sort_by(|a, b| (&b.0.date, &b.0.created_at).cmp(&(&a.0.date, &a.0.created_at)));
        recent.truncate(5);

        view! {
            <section class="hero">
                <p class="label">{format!("Your spending in {}", month_name(&month))}</p>
                <p class="total">{fmt_kr(totals[5])}</p>
                <p class="sub">{format!("{} in {}", fmt_kr(totals[4]), month_name(&months[4]))}</p>
                <ol class="trend" aria-label="Your spending, last six months">
                    {months.iter().zip(&totals).map(|(m, sum)| view! {
                        <li title=format!("{}: {}", month_name(m), fmt_kr(*sum))>
                            <i style=format!("height:{}%", sum * 100 / peak)></i>
                            <small>{month_name(m).get(..3).unwrap_or("")}</small>
                            <span class="sr">{fmt_kr(*sum)}</span>
                        </li>
                    }).collect_view()}
                </ol>
            </section>

            {sharing.then(|| view! {
                <div class="tiles">
                    <section><p class="label">"You are owed"</p><p class=owed_class>{fmt_kr(owed)}</p></section>
                    <section><p class="label">"You owe"</p><p class=owe_class>{fmt_kr(owe)}</p></section>
                </div>
            })}

            <section>
                <h2>"Latest"</h2>
                {if recent.is_empty() {
                    view! { <p class="empty">"No expenses yet. Open a space to add the first one."</p> }.into_any()
                } else {
                    view! {
                        <ul class="list">
                            {recent.iter().map(|(e, group)| view! {
                                <li class="row">
                                    <span class="ico" aria-hidden="true">{icon(&e.category)}</span>
                                    <span class="grow"><strong>{e.title.clone()}</strong><small>{format!("{group} · {}", short_date(&e.date))}</small></span>
                                    <span class="num">{fmt_kr(e.ore)}</span>
                                </li>
                            }).collect_view()}
                        </ul>
                    }.into_any()
                }}
            </section>
            <section>
                <h2>"Your spaces"</h2>
                <ul class="list">
                    {mine.iter().zip(&net).map(|(&(g, m), balance)| {
                        let names: Vec<&str> = g.members.iter().map(|m| m.name.as_str()).collect();
                        let who = if g.kind == Kind::Personal { String::new() } else { format!(" · {}", names.join(", ")) };
                        // An occasion is over in days, so its figure is the whole of it, as on its own page.
                        let (scope, period) = if g.kind == Kind::Occasion { ("", "in total") } else { (month.as_str(), "this month") };
                        let (class, standing) = match balance.signum() {
                            1 => ("pos", format!("you get {}", fmt_kr(*balance))),
                            -1 => ("neg", format!("you owe {}", fmt_kr(-*balance))),
                            _ => ("", period.to_string()),
                        };
                        view! {
                            <li><a class="row" href=format!("#{}", g.id)>
                                <span class="ico" aria-hidden="true">{g.kind.icon()}</span>
                                <span class="grow"><strong>{g.name.clone()}</strong><small>{g.kind.label()}{who}</small></span>
                                <span class="num">{fmt_kr(spent(g, m, scope).map(|(_, ore)| ore).sum())}<small class=class>{standing}</small></span>
                            </a></li>
                        }
                    }).collect_view()}
                </ul>
            </section>

            <section>
                <h2>{format!("Where it went in {}", month_name(&month))}</h2>
                {category_bars(categories, &[])}
            </section>

            <section>
                <h2>"Monthly payments"</h2>
                {if fixed.is_empty() {
                    view! {
                        <p class="empty">"Rent, subscriptions, insurance: open a space, add the payment once and tick “Repeat every month”. It is then recorded by itself."</p>
                    }.into_any()
                } else {
                    view! {
                        <p class="stat">{fmt_kr(fixed_sum)}<small>"your share each month"</small></p>
                        <ul class="list">
                            {fixed.iter().map(|(r, group, share)| view! {
                                <li class="row">
                                    <span class="ico" aria-hidden="true">{icon(&r.category)}</span>
                                    <span class="grow"><strong>{r.title.clone()}</strong><small>{format!("{group} · next {}", short_date(&r.next_due))}</small></span>
                                    <span class="num">{fmt_kr(*share)}</span>
                                </li>
                            }).collect_view()}
                        </ul>
                    }.into_any()
                }}
            </section>

        }
    });

    // One row per category with a column per month, so a creeping category shows up.
    let year = RwSignal::new(today()[..4].parse::<i32>().unwrap_or_default());
    let year_view = move || ctx.groups.with(|gs| {
        let year = year.get().to_string();
        let mine = my_id.with_value(|id| mine(gs, id));
        let months: Vec<Vec<(String, i64)>> = (1..=12).map(|month| {
            let month = format!("{year}-{month:02}");
            by_category(mine.iter().flat_map(|&(g, m)| spent(g, m, &month)))
        }).collect();
        let row = |ico: &'static str, name: String, per_month: Vec<i64>| {
            let peak = per_month.iter().copied().max().unwrap_or(0).max(1);
            let spoken: Vec<String> =
                per_month.iter().zip(MONTHS).filter(|(sum, _)| **sum > 0).map(|(sum, month)| format!("{month} {}", fmt_kr(*sum))).collect();
            view! {
                <li class="row">
                    <span class="ico" aria-hidden="true">{ico}</span>
                    <span class="grow">
                        <span class="row"><span>{name}</span><span class="num">{fmt_kr(per_month.iter().sum())}</span></span>
                        <span class="months" role="img" aria-label=spoken.join(", ")>
                            {per_month.iter().map(|sum| view! { <i style=format!("height:{}%", sum * 100 / peak)></i> }).collect_view()}
                        </span>
                    </span>
                </li>
            }
        };
        let everything = months.iter().map(|m| m.iter().map(|(_, sum)| *sum).sum::<i64>()).collect();
        let categories = by_category(mine.iter().flat_map(|&(g, m)| spent(g, m, &year)));
        view! {
            <ul class="list">
                {row("📅", "Everything".into(), everything)}
                {categories.into_iter().map(|(category, _)| {
                    let per_month = months.iter().map(|m| m.iter().find(|(c, _)| *c == category).map_or(0, |(_, sum)| *sum)).collect();
                    row(icon(&category), category, per_month)
                }).collect_view()}
            </ul>
        }
    });

    view! {
        <header class="top">
            <h1 class="brand"><img src="logo.svg" alt="" width="40" height="40" />"CoinSpender"</h1>
        </header>
        {overview}
        <details class="card">
            <summary>"The year, month by month"</summary>
            <div class="row">
                <button type="button" class="quiet" on:click=move |_| year.update(|y| *y -= 1)>{move || format!("‹ {}", year.get() - 1)}</button>
                <strong>{move || year.get()}</strong>
                <button type="button" class="quiet" on:click=move |_| year.update(|y| *y += 1)>{move || format!("{} ›", year.get() + 1)}</button>
            </div>
            <p><small>"Your share in every space. Each row has one column per month, January to December."</small></p>
            {year_view}
        </details>
        <details class="card">
            <summary>"New household or occasion"</summary>
            <form on:submit=create>
                <label>"Name"<input bind:value=name placeholder="Our flat, Skagen trip…" /></label>
                <label>"Type"
                    <select on:change=move |ev| kind.set(event_target_value(&ev))>
                        <option value="household">"Household: everyday shared costs"</option>
                        <option value="occasion">"Occasion: a trip, a dinner, a party"</option>
                    </select>
                </label>
                <label>"Other people (optional, comma-separated)"<input bind:value=others placeholder="Anna, Jonas" /></label>
                <p><small>"You are added automatically. The others can join later with an invite link."</small></p>
                <p class="error" role="alert">{move || error.get()}</p>
                <button type="submit" disabled=move || ctx.busy.get()>"Create"</button>
            </form>
        </details>
    }
}


/// What invite_info() in supabase/schema.sql returns.
#[derive(Clone, Deserialize)]
struct Invite {
    group_id: String,
    group_name: String,
    joined: bool,
    open_names: Vec<OpenName>,
}

#[derive(Clone, Deserialize)]
struct OpenName {
    id: String,
    name: String,
}

#[component]
fn Join(ctx: Ctx, code: String) -> impl IntoView {
    let code = StoredValue::new(code);
    let me = StoredValue::new(ctx.user.get_untracked().map(|u| u.name).unwrap_or_default());
    // None = still checking. Some(None) = the link is dead.
    let invite = RwSignal::new(None::<Option<Invite>>);
    // The person to join as: a member id, or empty to join as a new person.
    let choice = RwSignal::new(String::new());

    spawn_local(async move {
        let args = json!({ "code": code.get_value() }).to_string();
        // A mistyped code is not a valid uuid and comes back as an error: treat it like a dead link.
        let found = rpc("invite_info", &args).await.ok().and_then(|v| v.as_string());
        let found = found.and_then(|j| serde_json::from_str::<Option<Invite>>(&j).ok().flatten());
        match &found {
            Some(i) if i.joined => return go(&i.group_id),
            Some(i) => choice.set(i.open_names.iter().find(|n| me.with_value(|me| n.name == *me)).map(|n| n.id.clone()).unwrap_or_default()),
            None => {}
        }
        invite.set(Some(found));
    });

    let join = move |_| {
        let member_id = Some(choice.get()).filter(|c| !c.is_empty());
        let args = json!({ "code": code.get_value(), "member_id": member_id, "new_name": me.get_value() }).to_string();
        ctx.save(async move { rpc("join_group", &args).await }, |group_id| {
            go(&group_id.as_string().and_then(|j| serde_json::from_str::<String>(&j).ok()).unwrap_or_default());
        });
    };

    view! {
        {move || match invite.get() {
            None => view! { <p>"Checking the invite…"</p> }.into_any(),
            Some(None) => view! {
                <h1>"This invite doesn't work"</h1>
                <p>"The link has been replaced or is incomplete. Ask for a new one."</p>
                <a class="back" href="#">"‹ Overview"</a>
            }.into_any(),
            Some(Some(invite)) => view! {
                <h1>"Join "{invite.group_name}</h1>
                <section>
                    <label>"Who are you in this group?"
                        <select on:change=move |ev| choice.set(event_target_value(&ev))>
                            {invite.open_names.into_iter().map(|n| {
                                let id = n.id.clone();
                                view! { <option value=n.id prop:selected=move || choice.get() == id>{n.name}</option> }
                            }).collect_view()}
                            <option value="" prop:selected=move || choice.get().is_empty()>
                                {format!("I'm not on the list (join as {})", me.get_value())}
                            </option>
                        </select>
                    </label>
                    <button type="button" disabled=move || ctx.busy.get() on:click=join>"Join"</button>
                </section>
                <a class="back" href="#">"Not now"</a>
            }.into_any(),
        }}
    }
}


/// What a scan read, put to the person as a question. Scans never record money by themselves:
/// OCR misreads digits, so `fill` only goes into the form, and only on a yes.
#[derive(Clone)]
struct Scanned {
    question: String,
    /// Title, category, amount and date for the form. None = nothing usable was read.
    fill: Option<(String, &'static str, Option<String>, Option<String>)>,
}

/// The scanner over the expense form.
#[derive(Clone)]
enum Scan {
    Closed,
    /// Watching the camera until it reads something.
    Looking,
    /// Working on a photo; the text says what.
    Busy(&'static str),
    Read(Scanned),
}

fn unread(question: impl Into<String>) -> Scanned {
    Scanned { question: question.into(), fill: None }
}

fn receipt_read(receipt: scan::Receipt) -> Scanned {
    let (store, category) = receipt.store.unwrap_or(("Receipt", "Groceries"));
    let on = receipt.date.as_deref().map(|date| format!(" on {}", short_date(date))).unwrap_or_default();
    let question = match receipt.total {
        Some(total) => format!("{store}{on}. Is the total {}?", fmt_kr(total)),
        None => format!("Couldn't find the total. Use {store}{on} and type the total yourself?"),
    };
    Scanned { question, fill: Some((store.into(), category, Some(receipt.total.map(fmt_amount).unwrap_or_default()), receipt.date)) }
}

async fn barcode_read(code: String) -> Scanned {
    if code.is_empty() {
        return unread("No barcode found in that photo. Get closer and keep it sharp.");
    }
    // Only product numbers go to the lookup service; a QR code can hold anything.
    if !code.chars().all(|c| c.is_ascii_digit()) {
        return unread(format!("That code says: {code}"));
    }
    match lookup(&code).await {
        Ok(json) => match scan::product_label(&json.as_string().unwrap_or_default()) {
            Some(product) => Scanned { question: format!("{code} is {product}. Is that the right one?"), fill: Some((product, "Groceries", None, None)) },
            None => unread(format!("Barcode {code} isn't in Open Food Facts yet. Type a name instead.")),
        },
        Err(e) => {
            leptos::logging::error!("barcode lookup: {e:?}");
            unread("Barcode lookup failed. Check your connection and try again.")
        }
    }
}

#[component]
fn GroupPage(ctx: Ctx, id: String, adding: bool) -> impl IntoView {
    let id = StoredValue::new(id);
    // Falls back to an empty group so nothing panics in the instant between deleting it and leaving the page.
    let find = move |gs: &Vec<Group>| gs.iter().find(|g| id.with_value(|id| g.id == *id)).cloned().unwrap_or_default();
    let group = move || ctx.groups.with(find);
    let first = ctx.groups.with_untracked(find);
    let me = ctx.user.get_untracked().map(|u| u.id).unwrap_or_default();
    let shared = first.kind != Kind::Personal;
    let all_time = first.kind == Kind::Occasion;
    let creator = first.created_by == me;
    let created_by = first.created_by.clone();
    let my_member = first.members.iter().find(|m| m.user_id.as_deref() == Some(me.as_str())).or(first.members.first());
    let my_member = StoredValue::new(my_member.map(|m| m.id.clone()).unwrap_or_default());
    let everyone = move || ctx.groups.with_untracked(find).members.into_iter().map(|m| m.id).collect::<Vec<_>>();

    let title = RwSignal::new(String::new());
    let amount = RwSignal::new(String::new());
    let category = RwSignal::new(CATEGORIES[0].to_string());
    let date = RwSignal::new(today());
    let repeat = RwSignal::new(false);
    let paid_by = RwSignal::new(my_member.get_value());
    let split = RwSignal::new(everyone());
    // How the cost is split: "equal", "shares" (2 to 1) or "amounts" (exact kr each).
    let mode = RwSignal::new("equal".to_string());
    // What is typed next to each person in an uneven split, by member id.
    let parts = RwSignal::new(HashMap::<String, String>::new());
    // The entry being changed, as (table, id). None = the form adds a new one.
    let editing = RwSignal::new(None::<(&'static str, String)>);
    // An occasion abroad: the currency paid in and what one unit costs in kr, as last used on this device.
    let currency_key = StoredValue::new(format!("currency:{}", first.id));
    let remembered = storage().and_then(|s| currency_key.with_value(|key| s.get_item(key).ok().flatten())).unwrap_or_default();
    let (code, price) = remembered.split_once(' ').unwrap_or_default();
    let currency = RwSignal::new(code.to_string());
    let rate = RwSignal::new(price.to_string());
    let new_member = RwSignal::new(String::new());
    let budget_category = RwSignal::new(CATEGORIES[0].to_string());
    let budget_amount = RwSignal::new(String::new());
    let query = RwSignal::new(String::new());
    let error = RwSignal::new(String::new());
    let status = RwSignal::new(String::new());
    let pay_status = RwSignal::new(String::new());
    let invite_status = RwSignal::new("");
    let sheet = NodeRef::<leptos::html::Details>::new();

    // The currency code typed for an occasion, unless it is kroner. Changing an entry is always in kr.
    let foreign = move || {
        let code = currency.get().trim().to_uppercase();
        (all_time && editing.with(Option::is_none) && !matches!(code.as_str(), "" | "KR" | "DKK")).then_some(code)
    };

    // Empties the form and closes it. A split by shares stays for the next expense: in a household it is the same every time.
    let clear = move || {
        if editing.get_untracked().is_some() || mode.get_untracked() != "shares" {
            mode.set("equal".into());
            parts.set(HashMap::new());
        }
        if editing.get_untracked().is_some() {
            editing.set(None);
            date.set(today());
            paid_by.set(my_member.get_value());
            split.set(everyone());
        }
        title.set(String::new());
        amount.set(String::new());
        status.set(String::new());
        error.set(String::new());
        repeat.set(false);
        if let Some(sheet) = sheet.get_untracked() {
            sheet.set_open(false);
        }
    };

    // Puts an entry into the form to be changed. A monthly payment arrives dressed as an expense dated its next payment.
    let start_edit = move |table: &'static str, e: Expense| {
        let amounts = e.weights.iter().sum::<i64>() == e.ore;
        mode.set(if e.weights.is_empty() { "equal" } else if amounts { "amounts" } else { "shares" }.into());
        parts.set(e.split.iter().cloned().zip(e.weights.iter().map(|w| if amounts { fmt_amount(*w) } else { w.to_string() })).collect());
        title.set(e.title);
        amount.set(fmt_amount(e.ore));
        category.set(e.category);
        date.set(e.date);
        paid_by.set(e.paid_by);
        split.set(e.split);
        repeat.set(false);
        status.set(String::new());
        error.set(String::new());
        editing.set(Some((table, e.id)));
        if let Some(sheet) = sheet.get_untracked() {
            sheet.set_open(true);
            sheet.scroll_into_view();
        }
    };

    let add = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        let (mut what, people, when) = (title.get().trim().to_string(), split.get(), date.get());
        let Some(typed) = parse_ore(&amount.get()).filter(|ore| *ore > 0) else {
            return error.set("Enter the amount, for example 123,45.".into());
        };
        // A date input gives yyyy-mm-dd or nothing.
        if what.is_empty() || people.is_empty() || when.len() != 10 {
            return error.set("Add a description, a date and at least one person to split between.".into());
        }
        let how = mode.get();
        // One weight per person, in the order of `people`. An empty box is 1 share, or 0 kr.
        let weights: Option<Vec<i64>> = parts.with(|parts| {
            let part = |m: &String| parts.get(m).map(|s| s.trim()).filter(|s| !s.is_empty());
            match how.as_str() {
                "shares" => people.iter().map(|m| part(m).map_or(Some(1), |s| s.parse::<i64>().ok().filter(|n| (0..=100_000).contains(n)))).collect(),
                "amounts" => people.iter().map(|m| part(m).map_or(Some(0), parse_ore)).collect(),
                _ => Some(vec![]),
            }
        });
        let Some(weights) = weights.filter(|w| w.is_empty() || w.iter().any(|n| *n > 0)) else {
            return error.set(if how == "shares" { "Give each person a whole number of shares, for example 2 and 1." } else { "Give each person an amount, for example 123,45." }.into());
        };
        if how == "amounts" && weights.iter().try_fold(0i64, |sum, n| sum.checked_add(*n)) != Some(typed) {
            return error.set(format!("The amounts per person must add up to {}.", fmt_amount(typed)));
        }
        let ore = match foreign() {
            Some(code) => {
                let Some(ore) = convert(typed, &rate.get()).filter(|ore| *ore > 0) else {
                    return error.set(format!("Enter what 1 {code} costs in kr, for example 7,46."));
                };
                // shortcut: the foreign amount is kept only in the title; give it its own columns if it ever needs summing.
                what = format!("{what} ({} {code})", fmt_amount(typed));
                ore
            }
            None => typed,
        };
        let edit = editing.get();
        let monthly = edit.as_ref().map_or(repeat.get(), |(table, _)| *table == "recurring");
        // Every month from the start date up to today is recorded at once, so an old date would flood the list.
        if monthly && when[..7] < *shift_month(&today()[..7], -1) {
            return error.set("A monthly payment can start last month at the earliest.".into());
        }
        error.set(String::new());
        let mut row = json!({
            "title": what, "ore": ore, "category": category.get(), "paid_by": paid_by.get(), "split": people, "weights": weights,
        });
        let table = if monthly {
            row["day"] = json!(when[8..].parse::<u8>().unwrap_or(1));
            row["next_due"] = json!(when);
            "recurring"
        } else {
            row["date"] = json!(when);
            "expenses"
        };
        // The form is only cleared once the expense is safely stored.
        match edit {
            Some((_, entry)) => {
                let row = row.to_string();
                ctx.save(async move { update(table, &entry, &row).await }, move |_| clear());
            }
            None => {
                row["group_id"] = json!(id.get_value());
                let row = row.to_string();
                let used = foreign().map(|code| format!("{code} {}", rate.get().trim()));
                ctx.save(async move { insert(table, &row).await }, move |_| {
                    if let Some(storage) = storage().filter(|_| all_time) {
                        let _ = currency_key.with_value(|key| match &used {
                            Some(used) => storage.set_item(key, used),
                            None => storage.remove_item(key),
                        });
                    }
                    clear();
                });
            }
        }
    };

    let add_member = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        let name = new_member.get().trim().to_string();
        if name.is_empty() {
            return;
        }
        if group().members.iter().any(|m| m.name == name) {
            return ctx.error.set(format!("{name} is already in this group."));
        }
        let row = json!({ "group_id": id.get_value(), "name": name }).to_string();
        ctx.save(async move { insert("members", &row).await }, move |_| {
            // The new person takes part in the next expense by default.
            if let Some(m) = ctx.groups.with_untracked(find).members.into_iter().find(|m| m.name == name) {
                split.update(|s| s.push(m.id));
            }
            new_member.set(String::new());
        });
    };

    // An amount sets or changes the category's budget; an empty box removes it.
    let set_budget = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        let (category, typed) = (budget_category.get(), budget_amount.get());
        let existing = group().budgets.into_iter().find(|b| b.category == category).map(|b| b.id);
        let done = move |_| budget_amount.set(String::new());
        match (parse_ore(&typed).filter(|ore| *ore > 0), existing) {
            (Some(ore), Some(budget)) => {
                let row = json!({ "ore": ore }).to_string();
                ctx.save(async move { update("budgets", &budget, &row).await }, done);
            }
            (Some(ore), None) => {
                let row = json!({ "group_id": id.get_value(), "category": category, "ore": ore }).to_string();
                ctx.save(async move { insert("budgets", &row).await }, done);
            }
            (None, Some(budget)) if typed.trim().is_empty() => ctx.save(async move { remove("budgets", &budget).await }, done),
            (None, None) if typed.trim().is_empty() => {}
            _ => ctx.error.set("Enter the budget in kr, for example 3000.".into()),
        }
    };

    let export = move |_| {
        let g = group();
        let name: String = g.name.chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
        download(&format!("{name}.csv"), &csv(&g));
    };

    let delete_group = move |_| {
        if confirm("Delete this group and all its expenses, for everyone in it?") {
            ctx.save(async move { remove("groups", &id.get_value()).await }, |_| go(""));
        }
    };

    let invite_link = move || {
        let here = window().location();
        format!("{}{}#join={}", here.origin().unwrap_or_default(), here.pathname().unwrap_or_default(), group().invite_code)
    };
    let copy_link = move |_| {
        let link = invite_link();
        spawn_local(async move {
            invite_status.set(match copy(&link).await {
                Ok(_) => "Link copied. Paste it into a message to the people you share with.",
                Err(_) => "Couldn't copy automatically. Select the link above and copy it by hand.",
            });
        });
    };
    let replace_link = move |_| {
        if confirm("The current link will stop working. Make a new one?") {
            let args = json!({ "gid": id.get_value() }).to_string();
            ctx.save(async move { rpc("new_invite_code", &args).await }, move |_| {
                invite_status.set("New link made. The old one no longer works.");
            });
        }
    };

    let scan = RwSignal::new(Scan::Closed);
    let kind = RwSignal::new("receipt");
    // Counts what the scanner has been asked to do, so work that was closed or replaced knows to stop.
    let run = StoredValue::new(0u32);
    // Leaving the page with the scanner open must not leave the camera on.
    on_cleanup(camera_stop);

    let close = move || {
        run.update_value(|run| *run += 1);
        camera_stop();
        scan.set(Scan::Closed);
    };
    let show = move |read: Scanned| {
        camera_stop();
        scan.set(Scan::Read(read));
    };

    // Opens the camera and keeps looking until a "receipt" or a "barcode" has been read.
    let look = move |what: &'static str| {
        run.update_value(|run| *run += 1);
        let mine = run.get_value();
        kind.set(what);
        scan.set(Scan::Looking);
        spawn_local(async move {
            // False once this scan is closed, restarted or done, or the page is gone.
            let looking = move || run.try_get_value() == Some(mine) && scan.try_with_untracked(|scan| matches!(scan, Scan::Looking)) == Some(true);
            if let Err(e) = camera_start("scan-video").await {
                leptos::logging::error!("camera: {e:?}");
                if looking() {
                    show(unread("Couldn't open the camera. Allow the camera for this page and scan again, or take a photo instead."));
                }
                return;
            }
            let mut last_total = None;
            while looking() {
                let read = if what == "barcode" {
                    match frame_barcode("scan-video").await.map(|code| code.as_string().unwrap_or_default()) {
                        Ok(code) if code.is_empty() => None,
                        Ok(code) => Some(barcode_read(code).await),
                        Err(e) => {
                            leptos::logging::error!("barcode scan: {e:?}");
                            Some(unread("Couldn't look for barcodes. Check your connection and scan again, or take a photo instead."))
                        }
                    }
                } else {
                    match frame_text("scan-video").await {
                        Ok(text) => {
                            let receipt = scan::parse_receipt(&text.as_string().unwrap_or_default(), &today());
                            // The same total twice in a row: a blurred or half-visible receipt rarely misreads the same way twice.
                            let steady = receipt.total.is_some() && receipt.total == last_total;
                            last_total = receipt.total;
                            steady.then(|| receipt_read(receipt))
                        }
                        Err(e) => {
                            leptos::logging::error!("receipt scan: {e:?}");
                            Some(unread("Couldn't read from the camera. Check your connection and scan again, or take a photo instead."))
                        }
                    }
                };
                if let Some(read) = read.filter(|_| looking()) {
                    show(read);
                }
            }
        });
    };

    // A photo instead of the live camera: sharper, so better for a long receipt.
    let photo = move |_| {
        run.update_value(|run| *run += 1);
        let (mine, what) = (run.get_value(), kind.get_untracked());
        camera_stop();
        scan.set(Scan::Busy(if what == "barcode" { "Looking for a barcode…" } else { "Reading the receipt…" }));
        spawn_local(async move {
            let read = if what == "barcode" {
                match barcode("scan-photo").await {
                    Ok(code) => barcode_read(code.as_string().unwrap_or_default()).await,
                    Err(e) => {
                        leptos::logging::error!("barcode scan: {e:?}");
                        unread("Couldn't look for a barcode in that photo. Check your connection and try again.")
                    }
                }
            } else {
                match ocr("scan-photo").await {
                    Ok(text) => receipt_read(scan::parse_receipt(&text.as_string().unwrap_or_default(), &today())),
                    Err(e) => {
                        leptos::logging::error!("receipt scan: {e:?}");
                        unread("Couldn't read that photo. Check your connection, then try again with the receipt flat and well lit.")
                    }
                }
            };
            // Closed while the photo was being read: say nothing.
            if run.try_get_value() == Some(mine) {
                show(read);
            }
        });
    };

    // The person said yes: what was read goes into the form, for them to add.
    let accept = move |_| {
        if let Scan::Read(Scanned { fill: Some((what, sort, total, day)), .. }) = scan.get_untracked() {
            let priced = total.as_ref().is_some_and(|total| !total.is_empty());
            status.set(if priced { "Filled in from the scan. Check the rest, then tap Add expense." } else { "Filled in from the scan. Enter the amount to add it." }.into());
            title.set(what);
            category.set(sort.into());
            if let Some(total) = total {
                amount.set(total);
            }
            if let Some(day) = day {
                date.set(day);
            }
        }
        close();
    };

    view! {
        <a class="back" href="#">"‹ Overview"</a>
        <h1>{first.name.clone()}<small>{first.kind.label()}</small></h1>

        {move || {
            let month = today()[..7].to_string();
            let scope = if all_time { "" } else { month.as_str() };
            let g = group();
            let sums = by_category(g.expenses.iter().filter(|e| !e.settlement && e.date.starts_with(scope)).map(|e| (e.category.as_str(), e.ore)));
            let total: i64 = sums.iter().map(|(_, sum)| *sum).sum();
            view! {
                <section class="hero">
                    <p class="label">{if all_time { "Spent in total".to_string() } else { format!("Spent in {}", month_name(&month)) }}</p>
                    <p class="total">{fmt_kr(total)}</p>
                </section>
                <section>
                    <h2>"By category"</h2>
                    {category_bars(sums, &g.budgets)}
                </section>
            }
        }}

        <details class="add" node_ref=sheet open=adding>
            <summary>{move || if editing.with(Option::is_some) { "Change entry" } else { "Add expense" }}</summary>
            <form on:submit=add>
                <div class="scan">
                    <button type="button" class="btn" on:click=move |_| look("receipt")>"Scan receipt"</button>
                    <button type="button" class="btn" on:click=move |_| look("barcode")>"Scan barcode"</button>
                </div>
                <p role="status">{move || status.get()}</p>
                <label>"What"<input bind:value=title placeholder="Netto, rent, pizza…" /></label>
                <label>{move || format!("Amount ({})", foreign().unwrap_or("kr".into()))}
                    <input bind:value=amount inputmode="decimal" placeholder="123,45" />
                </label>
                <Show when=move || all_time && editing.with(Option::is_none)>
                    <div class="row">
                        <label class="grow">"Currency, if not kr"<input bind:value=currency placeholder="EUR" maxlength="3" autocapitalize="characters" /></label>
                        <label class="grow" hidden=move || foreign().is_none()>
                            {move || format!("1 {} in kr", foreign().unwrap_or_default())}
                            <input bind:value=rate inputmode="decimal" placeholder="7,46" />
                        </label>
                    </div>
                    // What will be recorded, so a mistyped rate is seen before it is saved.
                    <p role="status">{move || {
                        let ore = parse_ore(&amount.get()).and_then(|typed| convert(typed, &rate.get())).filter(|ore| *ore > 0)?;
                        foreign().map(|_| format!("Recorded as {}.", fmt_kr(ore)))
                    }}</p>
                </Show>
                <label>"Category"
                    <select on:change=move |ev| category.set(event_target_value(&ev))>
                        {CATEGORIES.into_iter().map(|c| view! { <option prop:selected=move || category.get() == c>{c}</option> }).collect_view()}
                    </select>
                </label>
                <label>
                    {move || match editing.get() {
                        Some(("recurring", _)) => "Next payment",
                        None if repeat.get() => "First payment",
                        _ => "Date",
                    }}
                    <input type="date" bind:value=date />
                </label>
                <label class="check" hidden=move || editing.with(Option::is_some)>
                    <input type="checkbox" prop:checked=move || repeat.get() on:change=move |_| repeat.update(|r| *r = !*r) />
                    "Repeat every month"
                </label>
                <Show when=move || repeat.get()>
                    <p><small>"Recorded by itself on this day each month, starting with the first payment. Good for rent and subscriptions."</small></p>
                </Show>
                {shared.then(|| view! {
                    <label>"Paid by"
                        <select on:change=move |ev| paid_by.set(event_target_value(&ev))>
                            {move || group().members.into_iter().map(|m| {
                                let id = m.id.clone();
                                view! { <option value=m.id prop:selected=move || paid_by.get() == id>{m.name}</option> }
                            }).collect_view()}
                        </select>
                    </label>
                    <fieldset>
                        <legend>"Split between"</legend>
                        <select aria-label="How to split" on:change=move |ev| mode.set(event_target_value(&ev))>
                            {[("equal", "Equally"), ("shares", "By shares, like 2 to 1"), ("amounts", "By exact amounts")].into_iter().map(|(value, text)| view! {
                                <option value=value prop:selected=move || mode.get() == value>{text}</option>
                            }).collect_view()}
                        </select>
                        {move || group().members.into_iter().map(|m| {
                            let (shown, toggled, taking_part, read, written) = (m.id.clone(), m.id.clone(), m.id.clone(), m.id.clone(), m.id);
                            let toggle = move |_| split.update(|s| match s.iter().position(|x| *x == toggled) {
                                Some(i) => { s.remove(i); }
                                None => s.push(toggled.clone()),
                            });
                            view! {
                                <div class="row">
                                    <label class="check grow">
                                        <input type="checkbox" prop:checked=move || split.with(|s| s.contains(&shown)) on:change=toggle />
                                        {m.name.clone()}
                                    </label>
                                    <input class="part" inputmode="decimal" aria-label=format!("{}'s part", m.name)
                                        hidden=move || mode.get() == "equal" || !split.with(|s| s.contains(&taking_part))
                                        placeholder=move || if mode.get() == "shares" { "1" } else { "0,00" }
                                        prop:value=move || parts.with(|p| p.get(&read).cloned().unwrap_or_default())
                                        on:input=move |ev| parts.update(|p| { p.insert(written.clone(), event_target_value(&ev)); }) />
                                </div>
                            }
                        }).collect_view()}
                    </fieldset>
                })}
                <p class="error" role="alert">{move || error.get()}</p>
                <button type="submit" disabled=move || ctx.busy.get()>
                    {move || if editing.with(Option::is_some) { "Save changes" } else if repeat.get() { "Add monthly payment" } else { "Add expense" }}
                </button>
                <button type="button" class="quiet wide" hidden=move || editing.with(Option::is_none) on:click=move |_| clear()>"Cancel"</button>
            </form>
        </details>

        // The video is always in the page, so the camera has somewhere to show the moment it opens.
        <div class="scanner" role="dialog" aria-label="Scanner" hidden=move || scan.with(|scan| matches!(scan, Scan::Closed))>
            <video id="scan-video" playsinline muted hidden=move || scan.with(|scan| !matches!(scan, Scan::Looking))></video>
            <p role="status">{move || match scan.get() {
                Scan::Closed => String::new(),
                Scan::Looking if kind.get() == "barcode" => "Point the camera at the barcode. It is read by itself.".into(),
                Scan::Looking => "Hold the whole receipt flat in the picture and keep still. It is read by itself; the first time takes a moment longer.".into(),
                Scan::Busy(doing) => doing.into(),
                Scan::Read(read) => read.question,
            }}</p>
            <div class="scan">
                <button type="button" hidden=move || scan.with(|scan| !matches!(scan, Scan::Read(Scanned { fill: Some(_), .. }))) on:click=accept>"Yes"</button>
                <button type="button" class="quiet" hidden=move || scan.with(|scan| !matches!(scan, Scan::Read(_))) on:click=move |_| look(kind.get_untracked())>"Scan again"</button>
                <label class="btn" hidden=move || scan.with(|scan| !matches!(scan, Scan::Looking | Scan::Read(Scanned { fill: None, .. })))>"Take a photo instead"
                    <input id="scan-photo" type="file" accept="image/*" capture="environment" on:change=photo />
                </label>
                <button type="button" class="quiet" on:click=move |_| close()>"Close"</button>
            </div>
        </div>

        {shared.then(|| view! {
            <section>
                <h2>"Balances"</h2>
                {move || {
                    let g = group();
                    let ids: Vec<String> = g.members.iter().map(|m| m.id.clone()).collect();
                    let bal = balances(&ids, g.expenses.iter());
                    let payments = settle(&bal).into_iter().map(|(from, to, ore)| {
                        let (from, to) = (g.members[from].clone(), g.members[to].clone());
                        let text = format!("{} pays {} {}", from.name, to.name, fmt_kr(ore));
                        let number = to.phone.clone();
                        // shortcut: MobilePay documents no link for paying a private person. This older, unofficial one is
                        // unconfirmed; if phones ignore it, delete the link and keep "Copy number".
                        let open_link = number.as_ref().map(|number| {
                            format!("mobilepay://send?phone={}&amount={}.{:02}&comment=CoinSpender", number.trim_start_matches("+45"), ore / 100, ore % 100)
                        });
                        let copy_number = number.clone().map(|number| move |_| {
                            let (number, copied) = (number.clone(), format!("Number copied. Open MobilePay, paste it under Send and send {}. Then tap Mark paid.", fmt_kr(ore)));
                            spawn_local(async move {
                                pay_status.set(match copy(&number).await {
                                    Ok(_) => copied,
                                    Err(_) => "Couldn't copy automatically. Type the number shown above into MobilePay.".into(),
                                });
                            });
                        });
                        let pay = move |_| {
                            let row = json!({
                                "group_id": id.get_value(), "title": format!("{} paid {}", from.name, to.name), "ore": ore,
                                "category": "Settlement", "date": today(), "paid_by": from.id, "split": [to.id], "settlement": true,
                            }).to_string();
                            ctx.save(async move { insert("expenses", &row).await }, move |_| pay_status.set(String::new()));
                        };
                        view! {
                            <li class="row pay">
                                <span class="grow">{text}{number.map(|number| view! { <small>{format!("MobilePay {number}")}</small> })}</span>
                                {open_link.map(|link| view! { <a class="btn quiet" href=link>"Open MobilePay"</a> })}
                                {copy_number.map(|copy_number| view! { <button type="button" class="quiet" on:click=copy_number>"Copy number"</button> })}
                                <button type="button" disabled=move || ctx.busy.get() on:click=pay>"Mark paid"</button>
                            </li>
                        }
                    }).collect_view();
                    view! {
                        <ul class="list">
                            {g.members.iter().zip(&bal).map(|(m, b)| {
                                let (class, text) = match b.signum() {
                                    1 => ("num pos", format!("gets back {}", fmt_kr(*b))),
                                    -1 => ("num neg", format!("owes {}", fmt_kr(-*b))),
                                    _ => ("num", "settled".to_string()),
                                };
                                let account = if m.user_id.is_some() { "has joined" } else { "not joined yet" };
                                view! {
                                    <li class="row">
                                        <span class="grow">{m.name.clone()}<small>{account}</small></span>
                                        <span class=class>{text}</span>
                                    </li>
                                }
                            }).collect_view()}
                        </ul>
                        <h3>"To settle up"</h3>
                        {if bal.iter().all(|b| *b == 0) {
                            view! { <p class="empty">"Nobody owes anything."</p> }.into_any()
                        } else {
                            view! { <ul class="list">{payments}</ul> }.into_any()
                        }}
                    }
                }}
                <p role="status">{move || pay_status.get()}</p>
            </section>
        })}

        {move || {
            let mut monthly = group().recurring;
            monthly.sort_by_key(|r| r.day);
            (!monthly.is_empty()).then(|| view! {
                <section>
                    <h2>"Monthly payments"</h2>
                    <ul class="list">
                        {monthly.into_iter().map(|r| {
                            let (change_label, label) = (format!("Change {}", r.title), format!("Stop {}", r.title));
                            let entry = Expense {
                                id: r.id.clone(), title: r.title.clone(), ore: r.ore, category: r.category.clone(), date: r.next_due.clone(),
                                paid_by: r.paid_by, split: r.split, weights: r.weights, settlement: false, created_at: String::new(),
                            };
                            let change = move |_| start_edit("recurring", entry.clone());
                            let stop = move |_| if confirm("Stop this monthly payment? What is already recorded stays.") {
                                let recurring_id = r.id.clone();
                                ctx.save(async move { remove("recurring", &recurring_id).await }, |_| {});
                            };
                            view! {
                                <li class="row">
                                    <span class="ico" aria-hidden="true">{icon(&r.category)}</span>
                                    <span class="grow"><strong>{r.title}</strong><small>{format!("Day {} of the month · next {}", r.day, short_date(&r.next_due))}</small></span>
                                    <span class="num">{fmt_kr(r.ore)}</span>
                                    <button type="button" class="del" aria-label=change_label on:click=change>"✎"</button>
                                    <button type="button" class="del" aria-label=label on:click=stop>"✕"</button>
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                </section>
            })
        }}

        <section>
            <h2>"Expenses"</h2>
            <div class="inline search">
                <input type="search" bind:value=query placeholder="Search: store, category, month…" aria-label="Search expenses" />
                <button type="button" class="quiet" on:click=export>"Save as CSV"</button>
            </div>
            <ul class="list">
                {move || {
                    let g = group();
                    let mut list = g.expenses;
                    list.sort_by(|a, b| (&b.date, &b.created_at).cmp(&(&a.date, &a.created_at)));
                    if list.is_empty() {
                        return view! { <li class="empty">"Nothing here yet."</li> }.into_any();
                    }
                    query.with(|query| list.retain(|e| matches(e, &g.members, query)));
                    if list.is_empty() {
                        return view! { <li class="empty">"Nothing matches that search."</li> }.into_any();
                    }
                    list.into_iter().map(|e| {
                        let payer = if shared && !e.settlement { format!(" · {} paid", name_of(&g.members, &e.paid_by)) } else { String::new() };
                        let uneven = if e.weights.is_empty() { "" } else { " · uneven split" };
                        let (change_label, label) = (format!("Change {}", e.title), format!("Delete {}", e.title));
                        // A repayment is not changed, only deleted and marked paid again.
                        let change = (!e.settlement).then(|| {
                            let entry = e.clone();
                            move |_| start_edit("expenses", entry.clone())
                        });
                        let expense_id = e.id.clone();
                        let delete = move |_| if confirm("Delete this entry?") {
                            let expense_id = expense_id.clone();
                            ctx.save(async move { remove("expenses", &expense_id).await }, |_| {});
                        };
                        view! {
                            <li class="row">
                                <span class="ico" aria-hidden="true">{icon(&e.category)}</span>
                                <span class="grow"><strong>{e.title}</strong><small>{format!("{} · {}{}{}", e.category, short_date(&e.date), payer, uneven)}</small></span>
                                <span class="num">{fmt_kr(e.ore)}</span>
                                {change.map(|change| view! { <button type="button" class="del" aria-label=change_label on:click=change>"✎"</button> })}
                                <button type="button" class="del" aria-label=label on:click=delete>"✕"</button>
                            </li>
                        }
                    }).collect_view().into_any()
                }}
            </ul>
        </section>

        <details class="card">
            <summary>{if all_time { "Budgets" } else { "Monthly budgets" }}</summary>
            <p>"Pick a category and what it may cost. Its bar at the top then fills towards the budget. Leave the amount empty to remove a budget."</p>
            <form class="inline" on:submit=set_budget>
                <select aria-label="Category" on:change=move |ev| budget_category.set(event_target_value(&ev))>
                    {CATEGORIES.into_iter().map(|c| view! { <option prop:selected=move || budget_category.get() == c>{c}</option> }).collect_view()}
                </select>
                <input bind:value=budget_amount inputmode="decimal" placeholder="kr" aria-label="Budget in kr" />
                <button type="submit" disabled=move || ctx.busy.get()>"Set"</button>
            </form>
        </details>

        {shared.then(|| view! {
            <details class="card">
                <summary>"People"</summary>
                <p>"A MobilePay number is shown to the others in this group when they owe that person money."</p>
                {move || group().members.into_iter().map(|m| {
                    let name = RwSignal::new(m.name.clone());
                    let phone = RwSignal::new(m.phone.clone().unwrap_or_default());
                    let myself = m.user_id.as_deref() == Some(me.as_str());
                    // The creator stays (they delete the group instead); someone who has joined is removed by themselves or the creator.
                    let removable = m.user_id.as_deref() != Some(created_by.as_str()) && (myself || creator || m.user_id.is_none());
                    let (member_id, leaving, old_name, shown_name) = (m.id.clone(), m.id, m.name.clone(), m.name.clone());
                    let save = move |ev: ev::SubmitEvent| {
                        ev.prevent_default();
                        let (new_name, number) = (name.get().trim().to_string(), phone.get().split_whitespace().collect::<String>());
                        if new_name.is_empty() {
                            return ctx.error.set("A person needs a name.".into());
                        }
                        if new_name != old_name && group().members.iter().any(|other| other.name == new_name) {
                            return ctx.error.set(format!("{new_name} is already in this group."));
                        }
                        let digits = number.strip_prefix('+').unwrap_or(&number);
                        if !number.is_empty() && !((8..=15).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_digit())) {
                            return ctx.error.set("A MobilePay number is 8 digits, for example 12 34 56 78.".into());
                        }
                        let row = json!({ "name": new_name, "phone": Some(&number).filter(|n| !n.is_empty()) }).to_string();
                        let member_id = member_id.clone();
                        ctx.save(async move { update("members", &member_id, &row).await }, |_| {});
                    };
                    let remove_person = move |_| {
                        let question = if myself { "Leave this group? You will no longer see it.".to_string() } else { format!("Remove {shown_name} from this group?") };
                        if confirm(&question) {
                            let args = json!({ "mid": leaving }).to_string();
                            let gone = leaving.clone();
                            ctx.save(async move { rpc("remove_member", &args).await }, move |_| {
                                if myself {
                                    return go("");
                                }
                                split.update(|s| s.retain(|x| *x != gone));
                                if paid_by.get_untracked() == gone {
                                    paid_by.set(my_member.get_value());
                                }
                            });
                        }
                    };
                    view! {
                        <form class="inline person" on:submit=save>
                            <input bind:value=name aria-label="Name" />
                            <input bind:value=phone inputmode="tel" placeholder="MobilePay number" aria-label=format!("{}'s MobilePay number", m.name) />
                            <button type="submit" class="quiet" disabled=move || ctx.busy.get()>"Save"</button>
                            {removable.then(|| view! {
                                <button type="button" class="quiet" on:click=remove_person>{if myself { "Leave" } else { "Remove" }}</button>
                            })}
                        </form>
                    }
                }).collect_view()}
                <form class="inline" on:submit=add_member>
                    <input bind:value=new_member placeholder="Add a person" aria-label="Add a person" />
                    <button type="submit">"Add"</button>
                </form>
            </details>
        })}

        {shared.then(|| view! {
            <details class="card">
                <summary>"Invite people"</summary>
                <p>"Send this link to the people you share with. Anyone who has it can join this group, so only share it privately."</p>
                <input readonly aria-label="Invite link" prop:value=invite_link />
                <div class="scan">
                    <button type="button" on:click=copy_link>"Copy link"</button>
                    <button type="button" class="quiet" on:click=replace_link>"Replace link"</button>
                </div>
                <p role="status">{move || invite_status.get()}</p>
            </details>
        })}

        {(shared && creator).then(|| view! { <button type="button" class="danger" on:click=delete_group>"Delete this group"</button> })}
    }
}

#[component]
fn Add(ctx: Ctx) -> impl IntoView {
    view! {
        <h1>"Add a charge"</h1>
        <section>
            <h2>"Which space?"</h2>
            <ul class="list">
                {move || ctx.groups.with(|gs| gs.iter().map(|g| view! {
                    <li><a class="row" href=format!("#add={}", g.id)>
                        <span class="ico" aria-hidden="true">{g.kind.icon()}</span>
                        <span class="grow"><strong>{g.name.clone()}</strong><small>{g.kind.label()}</small></span>
                    </a></li>
                }).collect_view())}
            </ul>
        </section>
    }
}

#[component]
fn Profile(ctx: Ctx) -> impl IntoView {
    let name = ctx.user.get_untracked().map(|u| u.name).unwrap_or_default();
    let password = RwSignal::new(String::new());
    let status = RwSignal::new("");

    let change = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        let new = password.get();
        if new.chars().count() < 8 {
            return ctx.error.set("Pick a password of at least 8 characters.".into());
        }
        ctx.save(async move { set_password(&new).await }, move |_| {
            password.set(String::new());
            status.set("Password changed.");
        });
    };

    let sign_out = move |_| {
        spawn_local(async move {
            match logout().await {
                Ok(_) => {
                    // The next person to sign in starts on the dashboard, not here.
                    go("");
                    ctx.user.set(None);
                    ctx.groups.set(vec![]);
                }
                Err(e) => ctx.error.set(message(e)),
            }
        })
    };

    view! {
        <h1>"Profile"</h1>
        <section>
            <p class="label">"Signed in as"</p>
            <p class="stat">{name}</p>
        </section>
        <form on:submit=change>
            <h2>"Change password"</h2>
            <label>"New password"<input type="password" bind:value=password minlength="8" autocomplete="new-password" /></label>
            <button type="submit" disabled=move || ctx.busy.get()>"Save password"</button>
            <p role="status">{move || status.get()}</p>
        </form>
        <button type="button" class="quiet wide" on:click=sign_out>"Sign out"</button>
    }
}

#[component]
fn Skat(ctx: Ctx) -> impl IntoView {
    // Tax figures stay on this device, under the account's own key: on a shared phone the next person does not see them.
    let key = StoredValue::new(format!("skat:{}", ctx.user.get_untracked().map(|u| u.id).unwrap_or_default()));
    let saved = storage().and_then(|s| key.with_value(|key| s.get_item(key).ok().flatten()));
    // Everything typed on this page, by field name, as typed.
    let form = RwSignal::new(saved.and_then(|json| serde_json::from_str::<HashMap<String, String>>(&json).ok()).unwrap_or_default());
    Effect::new(move |_| {
        let json = form.with(|f| serde_json::to_string(f).unwrap_or_default());
        if let Some(storage) = storage() {
            let _ = key.with_value(|key| storage.set_item(key, &json));
        }
    });
    let status = RwSignal::new(String::new());

    let typed = move |name: &str| form.with(|f| f.get(name).cloned().unwrap_or_default());
    let ore = move |name: &str| parse_ore(&typed(name)).unwrap_or(0);
    let set = move |name: &str, value: String| form.update(|f| { f.insert(name.into(), value); });
    let field = move |name: &'static str, label: &'static str, hint: &'static str| view! {
        <label>{label}
            <input inputmode="decimal" placeholder=hint prop:value=move || typed(name) on:input=move |ev| set(name, event_target_value(&ev)) />
        </label>
    };

    let year = move || Some(typed("year")).filter(|y| !y.is_empty()).unwrap_or_else(|| today()[..4].to_string());
    let rates = move || tax::rates(&year());
    let forskud = move || tax::Forskud {
        pay: ore("pay"), other: ore("other"), interest_in: ore("interest_in"), interest_out: ore("interest_out"),
        commute: ore("commute"), union: ore("union"), akasse: ore("akasse"), other_deductions: ore("other_deductions"),
        kommune: ore("kommune"), kirke: ore("kirke"),
    };
    // The months the payslip figures cover; December when nothing is chosen.
    let months = move || typed("months").parse::<i64>().unwrap_or(12);
    // Without pay and a kommuneskat there is nothing to calculate.
    let ready = move || ore("pay") > 0 && ore("kommune") > 0;

    // An import only fills in the form: the person checks the figures against Skat's before trusting the result.
    let import = move |_| {
        status.set("Reading the file…".into());
        spawn_local(async move {
            status.set(match pdf_text("forskud-file").await {
                Ok(text) => {
                    let found = tax::read_forskud(&text.as_string().unwrap_or_default());
                    for (name, _, value) in &found {
                        set(name, fmt_amount(*value));
                    }
                    if found.is_empty() {
                        "Couldn't find any figures in that file. Type them in below.".into()
                    } else {
                        let read: Vec<String> = found.iter().map(|(_, name, value)| format!("{name} {}", fmt_amount(*value))).collect();
                        format!("Read {}. Check each figure against Skat's, and fill in the rest by hand.", read.join(", "))
                    }
                }
                Err(e) => {
                    leptos::logging::error!("forskudsopgørelse import: {e:?}");
                    "Couldn't read that file. Save the forskudsopgørelse as a PDF and try again, or type the figures in below.".into()
                }
            });
        });
    };

    view! {
        <h1>"Skat"<small>"An estimate from the figures you give it. They stay on this phone."</small></h1>

        <section>
            <h2>"Your forskudsopgørelse"</h2>
            <p>"On skat.dk, open your forskudsopgørelse, print it and choose “Save as PDF”. Then pick the file here, or type the figures in."</p>
            <div class="scan">
                <label class="btn">"Import from Skat (PDF)"
                    <input id="forskud-file" type="file" accept="application/pdf,text/plain" on:change=import />
                </label>
            </div>
            <p role="status">{move || status.get()}</p>
            <label>"Year"
                <select on:change=move |ev| set("year", event_target_value(&ev))>
                    {tax::RATES.iter().map(|r| view! { <option prop:selected=move || rates().year == r.year>{r.year}</option> }).collect_view()}
                </select>
            </label>
            {field("pay", "Pay for the year, before AM-bidrag (felt 201)", "450.000")}
            {field("other", "Income without AM-bidrag: pension, dagpenge, SU", "0")}
            <div class="row">
                <span class="grow">{field("kommune", "Kommuneskat, %", "25,1")}</span>
                <span class="grow">{field("kirke", "Kirkeskat, %", "0")}</span>
            </div>
            {field("commute", "Kørselsfradrag (felt 417)", "0")}
            {field("union", "Fagforening (felt 458)", "0")}
            {field("akasse", "A-kasse (felt 439)", "0")}
            {field("interest_out", "Interest paid (felt 481, 483, 489)", "0")}
            {field("interest_in", "Interest earned", "0")}
            {field("other_deductions", "Other deductions", "0")}
        </section>

        <section>
            <h2>{move || format!("Tax for {}", rates().year)}</h2>
            {move || if ready() {
                let t = tax::tax(rates(), &forskud());
                view! {
                    <ul class="list">
                        <li class="row"><span>"AM-bidrag"</span><span class="num">{fmt_kr(t.am)}</span></li>
                        <li class="row"><span>"Income tax (A-skat)"</span><span class="num">{fmt_kr(t.income)}</span></li>
                        <li class="row"><strong>"In total"</strong><span class="num">{fmt_kr(t.am + t.income)}</span></li>
                    </ul>
                    <p><small>"Compare with the tax on your forskudsopgørelse. If they are far apart, something on it is not covered here."</small></p>
                }.into_any()
            } else {
                view! { <p class="empty">"Fill in your pay and kommuneskat to see the tax."</p> }.into_any()
            }}
        </section>

        <section>
            <h2>"Tidlig årsopgørelse"</h2>
            <p>"From your latest payslip: the totals for the year so far."</p>
            {field("paid_pay", "Pay so far, before AM-bidrag", "0")}
            {field("paid_tax", "A-skat withheld so far", "0")}
            <label>"The payslip is for"
                <select on:change=move |ev| set("months", event_target_value(&ev))>
                    {(1..=12i64).map(|n| view! { <option value=n prop:selected=move || months() == n>{MONTHS[n as usize - 1]}</option> }).collect_view()}
                </select>
            </label>
            {move || (ready() && ore("paid_pay") > 0).then(|| {
                let whole = tax::Forskud { pay: tax::full_year(ore("paid_pay"), months()), ..forskud() };
                let owed = tax::tax(rates(), &whole).income - tax::full_year(ore("paid_tax"), months());
                let (label, class, advice) = if owed > 0 {
                    ("You owe about", "stat neg", format!("Pay it on skat.dk by 31 December {} and no interest is added.", rates().year))
                } else {
                    ("You get back about", "stat pos", "Skat pays it out when the årsopgørelse is ready in the spring.".to_string())
                };
                view! {
                    <p class="label">{label}</p>
                    <p class=class>{fmt_kr(owed.abs())}</p>
                    <p><small>{advice}</small></p>
                }
            })}
        </section>

        <section>
            <h2>"Ways to improve it"</h2>
            <div class="row">
                <span class="grow">{field("km", "Km to work and back, a day", "0")}</span>
                <span class="grow">{field("days", "Days a year you drive", "216")}</span>
            </div>
            {move || if ready() {
                let on_track = tax::full_year(ore("paid_pay"), months());
                // Left empty, the days are the 216 shown in the box: a full-time year.
                let days = Some(ore("days") / 100).filter(|days| *days > 0).unwrap_or(216);
                let drive = tax::commute(rates(), ore("km") / 100, days);
                let tips = tax::advice(rates(), &forskud(), on_track, drive);
                if tips.is_empty() {
                    view! { <p class="empty">"Nothing to change, from what is filled in here."</p> }.into_any()
                } else {
                    view! { <ul class="list">{tips.into_iter().map(|tip| view! { <li>{tip}</li> }).collect_view()}</ul> }.into_any()
                }
            } else {
                view! { <p class="empty">"Fill in your pay and kommuneskat first."</p> }.into_any()
            }}
        </section>
    }
}
