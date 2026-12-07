mod model;
mod scan;

use leptos::prelude::*;
use leptos::{ev, task::spawn_local};
use model::*;
use serde::Deserialize;
use serde_json::json;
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
    #[wasm_bindgen(catch)]
    async fn load() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn rpc(function: &str, args: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn insert(table: &str, row: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn remove(table: &str, id: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn copy(text: &str) -> Result<JsValue, JsValue>;

    // Camera photo -> OCR text / barcode digits.
    #[wasm_bindgen(catch)]
    async fn ocr(input_id: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn barcode(input_id: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn lookup(code: &str) -> Result<JsValue, JsValue>;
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
    Join(String),
    Group(String),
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

    // The URL hash is the route: "#<group id>" or "#join=<invite code>". It makes the phone's back
    // button work and lets an invite link survive the detour through the login screen.
    let hash = || window().location().hash().unwrap_or_default().trim_start_matches('#').to_string();
    let route = RwSignal::new(hash());
    window_event_listener(ev::hashchange, move |_| route.set(hash()));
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
        let route = route.get();
        if let Some(code) = route.strip_prefix("join=") {
            return Screen::Join(code.to_string());
        }
        if ctx.groups.with(|gs| gs.iter().any(|g| g.id == route)) {
            Screen::Group(route)
        } else {
            Screen::Home
        }
    });

    view! {
        <main>
            <p class="error banner" role="alert">{move || ctx.error.get()}</p>
            {move || match screen.get() {
                Screen::Loading => view! { <p class="loading">"Loading…"</p> }.into_any(),
                Screen::Login => view! { <Login ctx joining=route.with_untracked(|r| r.starts_with("join=")) /> }.into_any(),
                Screen::Join(code) => view! { <Join ctx code /> }.into_any(),
                Screen::Group(id) => view! { <GroupPage ctx id /> }.into_any(),
                Screen::Home => view! { <Home ctx /> }.into_any(),
            }}
        </main>
    }
}

#[component]
fn Login(ctx: Ctx, joining: bool) -> impl IntoView {
    // Someone arriving through an invite link most likely has no account yet.
    let new_account = RwSignal::new(joining);
    let name = RwSignal::new(String::new());
    let email = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());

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
        <p><small>"No emails are sent, so a forgotten password cannot be reset from here. Keep it somewhere safe."</small></p>
    }
}

/// What one member carries of a group's spending in a month, as (category, øre) per expense.
fn spent<'a>(g: &'a Group, member: &'a str, month: &'a str) -> impl Iterator<Item = (&'a str, i64)> {
    let in_month = move |e: &&Expense| !e.settlement && e.date.starts_with(month);
    g.expenses.iter().filter(in_month).map(move |e| (e.category.as_str(), share_of(e.ore, &e.split, member)))
}

/// One member's net position in a group: positive = gets money back.
fn balance_of(g: &Group, member: &str) -> i64 {
    let ids: Vec<String> = g.members.iter().map(|m| m.id.clone()).collect();
    let bal = balances(&ids, g.expenses.iter());
    ids.iter().position(|id| id == member).map_or(0, |i| bal[i])
}

/// One row per category with a bar, the biggest filling the width.
fn category_bars(sums: Vec<(String, i64)>) -> impl IntoView {
    if sums.is_empty() {
        return view! { <p class="empty">"Nothing spent yet."</p> }.into_any();
    }
    let top = sums[0].1.max(1);
    view! {
        <ul class="list">
            {sums.into_iter().map(|(category, sum)| view! {
                <li class="row">
                    <span class="ico" aria-hidden="true">{icon(&category)}</span>
                    <span class="grow">
                        <span class="row"><span>{category}</span><span class="num">{fmt_kr(sum)}</span></span>
                        <span class="bar"><i style=format!("width:{}%", sum * 100 / top)></i></span>
                    </span>
                </li>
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

    let sign_out = move |_| {
        spawn_local(async move {
            match logout().await {
                Ok(_) => {
                    ctx.user.set(None);
                    ctx.groups.set(vec![]);
                }
                Err(e) => ctx.error.set(message(e)),
            }
        })
    };

    let overview = move || ctx.groups.with(|gs| {
        let month = today()[..7].to_string();
        // Each space with this account's member id in it. Every figure on this page is the account's own share.
        let mine: Vec<(&Group, &str)> = gs.iter().filter_map(|g| {
            let m = g.members.iter().find(|m| my_id.with_value(|id| m.user_id.as_deref() == Some(id.as_str())))?;
            Some((g, m.id.as_str()))
        }).collect();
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
            mine.iter().flat_map(|&(g, m)| g.recurring.iter().map(move |r| (r, g.name.as_str(), share_of(r.ore, &r.split, m)))).collect();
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
                {category_bars(categories)}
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
        }
    });

    view! {
        <header class="top">
            <h1 class="brand"><img src="logo.svg" alt="" width="40" height="40" />"CoinSpender"</h1>
            <button type="button" class="quiet" on:click=sign_out>"Sign out"</button>
        </header>
        {overview}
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
        <p class="foot">"Signed in as "{me.get_value()}</p>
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


#[component]
fn GroupPage(ctx: Ctx, id: String) -> impl IntoView {
    let id = StoredValue::new(id);
    // Falls back to an empty group so nothing panics in the instant between deleting it and leaving the page.
    let find = move |gs: &Vec<Group>| gs.iter().find(|g| id.with_value(|id| g.id == *id)).cloned().unwrap_or_default();
    let group = move || ctx.groups.with(find);
    let first = ctx.groups.with_untracked(find);
    let me = ctx.user.get_untracked().map(|u| u.id).unwrap_or_default();
    let shared = first.kind != Kind::Personal;
    let all_time = first.kind == Kind::Occasion;
    let creator = first.created_by == me;
    let my_member = first.members.iter().find(|m| m.user_id.as_deref() == Some(me.as_str())).or(first.members.first());

    let title = RwSignal::new(String::new());
    let amount = RwSignal::new(String::new());
    let category = RwSignal::new(CATEGORIES[0].to_string());
    let date = RwSignal::new(today());
    let repeat = RwSignal::new(false);
    let paid_by = RwSignal::new(my_member.map(|m| m.id.clone()).unwrap_or_default());
    let split = RwSignal::new(first.members.iter().map(|m| m.id.clone()).collect::<Vec<_>>());
    let new_member = RwSignal::new(String::new());
    let error = RwSignal::new("");
    let status = RwSignal::new(String::new());
    let invite_status = RwSignal::new("");
    let sheet = NodeRef::<leptos::html::Details>::new();

    let add = move |ev: ev::SubmitEvent| {
        ev.prevent_default();
        let (what, people, when) = (title.get().trim().to_string(), split.get(), date.get());
        let Some(ore) = parse_ore(&amount.get()).filter(|ore| *ore > 0) else {
            return error.set("Enter the amount, for example 123,45.");
        };
        // A date input gives yyyy-mm-dd or nothing.
        if what.is_empty() || people.is_empty() || when.len() != 10 {
            return error.set("Add a description, a date and at least one person to split between.");
        }
        let monthly = repeat.get();
        // Every month from the start date up to today is recorded at once, so an old date would flood the list.
        if monthly && when[..7] < *shift_month(&today()[..7], -1) {
            return error.set("A monthly payment can start last month at the earliest.");
        }
        error.set("");
        let mut row = json!({
            "group_id": id.get_value(), "title": what, "ore": ore, "category": category.get(),
            "paid_by": paid_by.get(), "split": people,
        });
        let table = if monthly {
            row["day"] = json!(when[8..].parse::<u8>().unwrap_or(1));
            row["next_due"] = json!(when);
            "recurring"
        } else {
            row["date"] = json!(when);
            "expenses"
        };
        let row = row.to_string();
        // The form is only cleared once the expense is safely stored.
        ctx.save(async move { insert(table, &row).await }, move |_| {
            title.set(String::new());
            amount.set(String::new());
            status.set(String::new());
            repeat.set(false);
            if let Some(sheet) = sheet.get_untracked() {
                sheet.set_open(false);
            }
        });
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

    // Scans only pre-fill the form: OCR misreads digits, so a person confirms before money is recorded.
    let scan_receipt = move |_| {
        status.set("Reading the receipt… the first scan downloads the Danish text reader, so give it a moment.".into());
        spawn_local(async move {
            let message = match ocr("receipt-photo").await {
                Ok(text) => {
                    let receipt = scan::parse_receipt(&text.as_string().unwrap_or_default(), &today());
                    let (store, kind) = receipt.store.unwrap_or(("Receipt", "Groceries"));
                    title.set(store.into());
                    category.set(kind.into());
                    amount.set(receipt.total.map(fmt_amount).unwrap_or_default());
                    let on = receipt.date.map(|d| {
                        let on = format!(" on {}", short_date(&d));
                        date.set(d);
                        on
                    });
                    match receipt.total {
                        Some(total) => format!("Read {store}, {}{}. Check it against the receipt, then tap Add expense.", fmt_kr(total), on.unwrap_or_default()),
                        None => "Couldn't find the total on that photo. Type it in below.".into(),
                    }
                }
                Err(e) => {
                    leptos::logging::error!("receipt scan: {e:?}");
                    "Couldn't read that photo. Check your connection, then try again with the receipt flat and well lit.".into()
                }
            };
            status.set(message);
        });
    };

    let scan_barcode = move |_| {
        status.set("Looking for a barcode…".into());
        spawn_local(async move {
            let found = async {
                let code = barcode("barcode-photo").await?.as_string().unwrap_or_default();
                // Only product numbers go to the lookup service; a QR code can hold anything.
                if code.is_empty() || !code.chars().all(|c| c.is_ascii_digit()) {
                    return Ok((code, None));
                }
                let json = lookup(&code).await?.as_string().unwrap_or_default();
                Ok::<_, JsValue>((code, scan::product_label(&json)))
            };
            status.set(match found.await {
                Ok((code, Some(product))) => {
                    title.set(product.clone());
                    category.set("Groceries".into());
                    format!("{code} is {product}. Enter the price to add it.")
                }
                Ok((code, None)) if code.is_empty() => "No barcode found in that photo. Get closer and keep it sharp.".into(),
                Ok((code, None)) if code.chars().all(|c| c.is_ascii_digit()) => {
                    format!("Barcode {code} isn't in Open Food Facts yet. Type a name instead.")
                }
                Ok((code, None)) => format!("That code says: {code}"),
                Err(e) => {
                    leptos::logging::error!("barcode scan: {e:?}");
                    "Barcode lookup failed. Check your connection and try again.".into()
                }
            });
        });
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
                    {category_bars(sums)}
                </section>
            }
        }}

        <details class="add" node_ref=sheet>
            <summary>"Add expense"</summary>
            <form on:submit=add>
                <div class="scan">
                    <label class="btn">"Scan receipt"
                        <input id="receipt-photo" type="file" accept="image/*" capture="environment" on:change=scan_receipt />
                    </label>
                    <label class="btn">"Scan barcode"
                        <input id="barcode-photo" type="file" accept="image/*" capture="environment" on:change=scan_barcode />
                    </label>
                </div>
                <p role="status">{move || status.get()}</p>
                <label>"What"<input bind:value=title placeholder="Netto, rent, pizza…" /></label>
                <label>"Amount (kr)"<input bind:value=amount inputmode="decimal" placeholder="123,45" /></label>
                <label>"Category"
                    <select on:change=move |ev| category.set(event_target_value(&ev))>
                        {CATEGORIES.into_iter().map(|c| view! { <option prop:selected=move || category.get() == c>{c}</option> }).collect_view()}
                    </select>
                </label>
                <label>{move || if repeat.get() { "First payment" } else { "Date" }}<input type="date" bind:value=date /></label>
                <label class="check">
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
                        <legend>"Split equally between"</legend>
                        {move || group().members.into_iter().map(|m| {
                            let (shown, toggled) = (m.id.clone(), m.id);
                            let toggle = move |_| split.update(|s| match s.iter().position(|x| *x == toggled) {
                                Some(i) => { s.remove(i); }
                                None => s.push(toggled.clone()),
                            });
                            view! {
                                <label class="check">
                                    <input type="checkbox" prop:checked=move || split.with(|s| s.contains(&shown)) on:change=toggle />
                                    {m.name}
                                </label>
                            }
                        }).collect_view()}
                    </fieldset>
                })}
                <p class="error" role="alert">{move || error.get()}</p>
                <button type="submit" disabled=move || ctx.busy.get()>
                    {move || if repeat.get() { "Add monthly payment" } else { "Add expense" }}
                </button>
            </form>
        </details>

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
                        let pay = move |_| {
                            let row = json!({
                                "group_id": id.get_value(), "title": format!("{} paid {}", from.name, to.name), "ore": ore,
                                "category": "Settlement", "date": today(), "paid_by": from.id, "split": [to.id], "settlement": true,
                            }).to_string();
                            ctx.save(async move { insert("expenses", &row).await }, |_| {});
                        };
                        view! {
                            <li class="row">
                                <span>{text}</span>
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
                <form class="inline" on:submit=add_member>
                    <input bind:value=new_member placeholder="Add a person" aria-label="Add a person" />
                    <button type="submit">"Add"</button>
                </form>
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
                            let label = format!("Stop {}", r.title);
                            let stop = move |_| if confirm("Stop this monthly payment? What is already recorded stays.") {
                                let recurring_id = r.id.clone();
                                ctx.save(async move { remove("recurring", &recurring_id).await }, |_| {});
                            };
                            view! {
                                <li class="row">
                                    <span class="ico" aria-hidden="true">{icon(&r.category)}</span>
                                    <span class="grow"><strong>{r.title}</strong><small>{format!("Day {} of the month · next {}", r.day, short_date(&r.next_due))}</small></span>
                                    <span class="num">{fmt_kr(r.ore)}</span>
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
            <ul class="list">
                {move || {
                    let g = group();
                    let mut list = g.expenses;
                    list.sort_by(|a, b| (&b.date, &b.created_at).cmp(&(&a.date, &a.created_at)));
                    if list.is_empty() {
                        return view! { <li class="empty">"Nothing here yet."</li> }.into_any();
                    }
                    list.into_iter().map(|e| {
                        let payer = if shared && !e.settlement { format!(" · {} paid", name_of(&g.members, &e.paid_by)) } else { String::new() };
                        let label = format!("Delete {}", e.title);
                        let delete = move |_| if confirm("Delete this entry?") {
                            let expense_id = e.id.clone();
                            ctx.save(async move { remove("expenses", &expense_id).await }, |_| {});
                        };
                        view! {
                            <li class="row">
                                <span class="ico" aria-hidden="true">{icon(&e.category)}</span>
                                <span class="grow"><strong>{e.title}</strong><small>{format!("{} · {}{}", e.category, short_date(&e.date), payer)}</small></span>
                                <span class="num">{fmt_kr(e.ore)}</span>
                                <button type="button" class="del" aria-label=label on:click=delete>"✕"</button>
                            </li>
                        }
                    }).collect_view().into_any()
                }}
            </ul>
        </section>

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
