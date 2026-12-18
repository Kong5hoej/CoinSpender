//! Data model and money maths. No browser APIs in here, so `cargo test` covers it.
use serde::Deserialize;

pub const CATEGORIES: [&str; 10] = [
    "Groceries", "Dining", "Transport", "Housing", "Utilities",
    "Entertainment", "Shopping", "Health", "Travel", "Other",
];

// These structs mirror the rows in supabase/schema.sql; extra columns are ignored.
#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Personal,
    Household,
    Occasion,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Personal => "Personal",
            Kind::Household => "Household",
            Kind::Occasion => "Occasion",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Kind::Personal => "👤",
            Kind::Household => "🏡",
            Kind::Occasion => "🎉",
        }
    }
}

/// A person in a group. `user_id` is set once they have joined with their own account.
#[derive(Clone, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub user_id: Option<String>,
    /// MobilePay number, shown to the people who owe them money.
    pub phone: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct Expense {
    pub id: String,
    pub title: String,
    /// Amount in øre. Money is integers everywhere, never floats.
    pub ore: i64,
    pub category: String,
    /// yyyy-mm-dd
    pub date: String,
    /// Member id.
    pub paid_by: String,
    /// Member ids sharing the cost.
    pub split: Vec<String>,
    /// One weight per person in `split` (shares like 2 and 1, or exact øre). Empty = equal shares.
    pub weights: Vec<i64>,
    /// A repayment between two members: counts for balances, not for spending.
    pub settlement: bool,
    pub created_at: String,
}

/// A payment that comes every month (rent, a subscription). post_recurring() in
/// supabase/schema_2_monthly_payments.sql records it as an expense each time it falls due.
#[derive(Clone, Deserialize)]
pub struct Recurring {
    pub id: String,
    pub title: String,
    pub ore: i64,
    pub category: String,
    /// Day of the month it is paid.
    pub day: u8,
    /// yyyy-mm-dd of the next payment that is not recorded yet.
    pub next_due: String,
    pub paid_by: String,
    pub split: Vec<String>,
    pub weights: Vec<i64>,
}

/// A spending limit for one category: per month, or for the whole of an occasion.
#[derive(Clone, Deserialize)]
pub struct Budget {
    pub id: String,
    pub category: String,
    pub ore: i64,
}

#[derive(Clone, Default, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub invite_code: String,
    /// User id of the account that may delete the group.
    pub created_by: String,
    pub members: Vec<Member>,
    pub expenses: Vec<Expense>,
    pub recurring: Vec<Recurring>,
    pub budgets: Vec<Budget>,
}

/// A job paid by the hour, with the work logged on it. Private to the account (supabase/schema_4_jobs.sql).
#[derive(Clone, Default, Deserialize)]
pub struct Job {
    pub id: String,
    pub name: String,
    /// Pay for one hour, in øre.
    pub hourly_ore: i64,
    /// The day of the month a pay period starts: 1 = calendar months, 21 = from the 21st to the 20th.
    pub period_day: u8,
    /// The employer wants the monthly timesheet (timesheet.rs). The three below go in its heading.
    pub timesheet: bool,
    pub sheet_name: String,
    pub sheet_number: String,
    pub sheet_dept: String,
    pub shifts: Vec<Shift>,
}

/// One stretch of work on a job.
#[derive(Clone, Default, Deserialize)]
pub struct Shift {
    pub id: String,
    /// yyyy-mm-dd, the day it started.
    pub date: String,
    /// Minutes after midnight. An end at or before the start is on the next day (a night shift).
    pub start_min: i64,
    pub end_min: i64,
    /// Unpaid break, in minutes.
    pub break_min: i64,
}

impl Shift {
    /// The end counted from the midnight before the start, so a night shift ends past 1440.
    pub fn end(&self) -> i64 {
        if self.end_min > self.start_min { self.end_min } else { self.end_min + 1440 }
    }

    /// Paid minutes: start to end, less the break.
    pub fn minutes(&self) -> i64 {
        (self.end() - self.start_min - self.break_min).max(0)
    }
}

impl Job {
    /// Minutes worked and øre earned in the pay period that ends in `month` ("2026-12").
    pub fn month(&self, month: &str) -> (i64, i64) {
        let minutes = self.shifts.iter().filter(|s| pay_month(&s.date, self.period_day) == month).map(Shift::minutes).sum();
        (minutes, pay(minutes, self.hourly_ore))
    }
}

/// Minutes at an hourly wage -> øre, rounded.
pub fn pay(minutes: i64, hourly_ore: i64) -> i64 {
    (minutes * hourly_ore + 30) / 60
}

/// The month ("2026-12") a day's work is paid in: the month its pay period ends.
pub fn pay_month(date: &str, period_day: u8) -> String {
    let month = date.get(..7).unwrap_or("");
    let day = date.get(8..10).and_then(|d| d.parse::<u8>().ok()).unwrap_or(1);
    if period_day > 1 && day >= period_day { shift_month(month, 1) } else { month.to_string() }
}

/// First and last day of the pay period that ends in `month`: for periods starting on the 21st,
/// 21 November to 20 December; for calendar months, the month itself.
pub fn period(month: &str, period_day: u8) -> (String, String) {
    if period_day <= 1 {
        let next = day_number(&format!("{}-01", shift_month(month, 1))).unwrap_or(0);
        return (format!("{month}-01"), date_of(next - 1));
    }
    (format!("{}-{period_day:02}", shift_month(month, -1)), format!("{month}-{:02}", period_day - 1))
}

/// "09:30" -> 570 minutes after midnight.
pub fn parse_time(s: &str) -> Option<i64> {
    let (hours, minutes) = s.trim().split_once(':')?;
    // A time field may add seconds: "09:30:00".
    let (hours, minutes) = (hours.parse::<i64>().ok()?, minutes.get(..2)?.parse::<i64>().ok()?);
    ((0..24).contains(&hours) && (0..60).contains(&minutes)).then_some(hours * 60 + minutes)
}

/// 570 -> "09:30". Past midnight it starts over.
pub fn fmt_time(minutes: i64) -> String {
    let minutes = minutes.rem_euclid(1440);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// 270 minutes -> "4,5" hours, to the nearest hundredth.
pub fn fmt_hours(minutes: i64) -> String {
    let hundredths = (minutes * 100 + 30) / 60;
    let text = format!("{},{:02}", hundredths / 100, hundredths % 100);
    text.trim_end_matches('0').trim_end_matches(',').to_string()
}

pub const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// Day number -> its place in the week: 0 = Monday.
pub fn weekday(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize // day 0, 1 January 1970, was a Thursday
}

/// "yyyy-mm-dd" -> days since 1 January 1970, so dates can be counted with. None if it is not a date.
pub fn day_number(date: &str) -> Option<i64> {
    let part = |range: std::ops::Range<usize>| date.get(range).and_then(|n| n.parse::<i64>().ok());
    let (year, month, day) = (part(0..4)?, part(5..7)?, part(8..10)?);
    if date.len() != 10 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Years are counted from 1 March: the leap day then comes last, and a month's first day is a plain formula.
    let year = if month <= 2 { year - 1 } else { year };
    let (era, in_era) = (year.div_euclid(400), year.rem_euclid(400));
    let in_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    Some(era * 146097 + in_era * 365 + in_era / 4 - in_era / 100 + in_year - 719468)
}

/// The reverse of day_number.
pub fn date_of(day: i64) -> String {
    let day = day + 719468;
    let (era, in_era) = (day.div_euclid(146097), day.rem_euclid(146097));
    let year = (in_era - in_era / 1460 + in_era / 36524 - in_era / 146096) / 365;
    let in_year = in_era - (365 * year + year / 4 - year / 100);
    let from_march = (5 * in_year + 2) / 153;
    let month = (from_march + 2) % 12 + 1;
    format!("{:04}-{:02}-{:02}", year + era * 400 + (month <= 2) as i64, month, in_year - (153 * from_march + 2) / 5 + 1)
}

pub fn name_of(members: &[Member], id: &str) -> String {
    members.iter().find(|m| m.id == id).map(|m| m.name.clone()).unwrap_or_default()
}

pub fn icon(category: &str) -> &'static str {
    match category {
        "Groceries" => "🛒",
        "Dining" => "🍽️",
        "Transport" => "🚌",
        "Housing" => "🏠",
        "Utilities" => "💡",
        "Entertainment" => "🎬",
        "Shopping" => "🛍️",
        "Health" => "💊",
        "Travel" => "✈️",
        "Settlement" => "🤝",
        _ => "📦",
    }
}

pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];

/// "2026-12" (or a full date) -> "December".
pub fn month_name(date: &str) -> &'static str {
    let month = date.get(5..7).and_then(|m| m.parse::<usize>().ok()).unwrap_or(0);
    MONTHS.get(month.wrapping_sub(1)).copied().unwrap_or("")
}

/// "2026-12-07" -> "7 Dec".
pub fn short_date(date: &str) -> String {
    let day = date.get(8..10).unwrap_or("").trim_start_matches('0');
    format!("{day} {}", month_name(date).get(..3).unwrap_or(""))
}

/// "2026-12" moved by a number of months: -1 gives "2026-11".
pub fn shift_month(month: &str, by: i32) -> String {
    let part = |range: std::ops::Range<usize>| month.get(range).and_then(|n| n.parse::<i32>().ok()).unwrap_or(1);
    let n = part(0..4) * 12 + part(5..7) - 1 + by;
    format!("{:04}-{:02}", n.div_euclid(12), n.rem_euclid(12) + 1)
}

/// One person's part of an amount split between `split`: nothing if they are not in it.
pub fn share_of(ore: i64, split: &[String], weights: &[i64], member: &str) -> i64 {
    split.iter().position(|m| m == member).map_or(0, |i| shares(ore, split.len(), weights)[i])
}

/// Search: every word typed must appear in the title, category, date, month name or payer.
pub fn matches(e: &Expense, members: &[Member], query: &str) -> bool {
    let hay = format!("{} {} {} {} {}", e.title, e.category, e.date, month_name(&e.date), name_of(members, &e.paid_by)).to_lowercase();
    query.to_lowercase().split_whitespace().all(|word| hay.contains(word))
}

/// The group's entries as a spreadsheet file, oldest first. Semicolons and decimal commas: what Excel expects in Denmark.
pub fn csv(g: &Group) -> String {
    let cell = |s: &str| {
        // Excel runs a cell that starts with one of these as a formula, and other people typed these titles.
        let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_string() };
        format!("\"{}\"", s.replace('"', "\"\""))
    };
    let plain = |ore: i64| format!("{},{:02}", ore / 100, ore % 100);
    let mut list: Vec<&Expense> = g.expenses.iter().collect();
    list.sort_by(|a, b| (&a.date, &a.created_at).cmp(&(&b.date, &b.created_at)));
    // The first character tells Excel the file is UTF-8, so æ, ø and å survive.
    let mut out = String::from("\u{feff}Date;What;Category;Amount;Paid by;Split;Repayment\r\n");
    for e in list {
        let parts: Vec<String> = e.split.iter().zip(shares(e.ore, e.split.len(), &e.weights))
            .map(|(id, share)| format!("{} {}", name_of(&g.members, id), plain(share))).collect();
        out += &format!("{};{};{};{};{};{};{}\r\n", e.date, cell(&e.title), cell(&e.category), plain(e.ore),
            cell(&name_of(&g.members, &e.paid_by)), cell(&parts.join(", ")), if e.settlement { "yes" } else { "" });
    }
    out
}

/// A foreign amount (in hundredths) and the typed price of one unit in kr ("7,46") -> øre, rounded.
pub fn convert(amount: i64, rate: &str) -> Option<i64> {
    let rate = rate.trim().replace(',', ".");
    let (whole, frac) = rate.split_once('.').unwrap_or((&rate, ""));
    if !whole.chars().chain(frac.chars()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let digits: i128 = format!("{whole}{frac}").parse().ok()?;
    let scale = 10i128.checked_pow(frac.len() as u32)?;
    i64::try_from((amount as i128).checked_mul(digits)?.checked_add(scale / 2)? / scale).ok()
}

/// Sums (category, øre) pairs per category, biggest first.
pub fn by_category<'a>(items: impl Iterator<Item = (&'a str, i64)>) -> Vec<(String, i64)> {
    let mut sums: Vec<(String, i64)> = vec![];
    for (category, ore) in items.filter(|(_, ore)| *ore != 0) {
        match sums.iter_mut().find(|(c, _)| c == category) {
            Some((_, sum)) => *sum += ore,
            None => sums.push((category.to_string(), ore)),
        }
    }
    sums.sort_by_key(|(_, sum)| -*sum);
    sums
}

/// "123", "123,45", "123.45", "1.234,56" -> øre.
pub fn parse_ore(s: &str) -> Option<i64> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    // The last separator is a decimal point only if 0-2 digits follow it; otherwise it groups thousands.
    let (whole, frac) = match s.rfind([',', '.']) {
        Some(i) if s.len() - i - 1 <= 2 => (&s[..i], &s[i + 1..]),
        _ => (s.as_str(), ""),
    };
    let whole: String = whole.chars().filter(|c| !matches!(c, '.' | ',')).collect();
    if (whole.is_empty() && frac.is_empty()) || !whole.chars().chain(frac.chars()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let kr: i64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    let ore: i64 = match frac.len() {
        0 => 0,
        1 => frac.parse::<i64>().ok()? * 10,
        _ => frac.parse().ok()?,
    };
    kr.checked_mul(100)?.checked_add(ore)
}

/// 123456 -> "1.234,56" (Danish formatting).
pub fn fmt_amount(ore: i64) -> String {
    let abs = ore.abs();
    let mut whole = (abs / 100).to_string();
    let mut i = whole.len();
    while i > 3 {
        i -= 3;
        whole.insert(i, '.');
    }
    format!("{}{},{:02}", if ore < 0 { "-" } else { "" }, whole, abs % 100)
}

pub fn fmt_kr(ore: i64) -> String {
    format!("{} kr", fmt_amount(ore))
}

/// Splits an amount between `n` people by weight; without one weight each, equally.
/// Leftover øre go to the first people who take part, so shares always sum to the total.
pub fn shares(ore: i64, n: usize, weights: &[i64]) -> Vec<i64> {
    let equal = vec![1; n];
    let weights = if weights.len() == n { weights } else { &equal };
    let sum: i128 = weights.iter().map(|w| *w as i128).sum();
    if sum <= 0 {
        return vec![0; n];
    }
    let mut out: Vec<i64> = weights.iter().map(|w| (ore as i128 * *w as i128 / sum) as i64).collect();
    let mut left = ore - out.iter().sum::<i64>();
    for (share, _) in out.iter_mut().zip(weights).filter(|(_, w)| **w > 0) {
        if left > 0 {
            *share += 1;
            left -= 1;
        }
    }
    out
}

/// Net position per member id, in `members` order: positive = gets money back, negative = owes.
pub fn balances<'a>(members: &[String], expenses: impl Iterator<Item = &'a Expense>) -> Vec<i64> {
    let mut bal = vec![0; members.len()];
    let pos = |name: &String| members.iter().position(|m| m == name);
    for e in expenses {
        if let Some(p) = pos(&e.paid_by) {
            bal[p] += e.ore;
        }
        for (who, share) in e.split.iter().zip(shares(e.ore, e.split.len(), &e.weights)) {
            if let Some(p) = pos(who) {
                bal[p] -= share;
            }
        }
    }
    bal
}

/// Who pays whom to clear all balances: the biggest debtor pays the biggest creditor, repeat.
/// Returns (from, to, øre) as indexes into the balances.
pub fn settle(bal: &[i64]) -> Vec<(usize, usize, i64)> {
    let mut bal = bal.to_vec();
    let mut payments = vec![];
    loop {
        let Some((from, &debt)) = bal.iter().enumerate().min_by_key(|(_, b)| **b) else { return payments };
        let Some((to, &credit)) = bal.iter().enumerate().max_by_key(|(_, b)| **b) else { return payments };
        let pay = (-debt).min(credit);
        if pay <= 0 {
            return payments;
        }
        bal[from] += pay;
        bal[to] -= pay;
        payments.push((from, to, pay));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expense(ore: i64, paid_by: &str, split: &[&str]) -> Expense {
        Expense {
            id: String::new(), title: String::new(), ore, category: String::new(), date: String::new(),
            paid_by: paid_by.into(), split: split.iter().map(|s| s.to_string()).collect(), weights: vec![], settlement: false,
            created_at: String::new(),
        }
    }

    #[test]
    fn reads_what_supabase_sends() {
        let json = r#"[{"id":"g1","name":"Our flat","kind":"household","invite_code":"c1","created_by":"u1","created_at":"2026-11-30T10:00:00+00:00",
            "members":[{"id":"m1","seq":1,"group_id":"g1","name":"Anna","user_id":"u1","phone":"12345678"},
                {"id":"m2","seq":2,"group_id":"g1","name":"Ben","user_id":null,"phone":null}],
            "expenses":[{"id":"e1","group_id":"g1","title":"Netto","ore":30000,"category":"Groceries","date":"2026-11-30",
                "paid_by":"m1","split":["m1","m2"],"weights":[],"settlement":false,"created_at":"2026-11-30T10:05:00+00:00"}],
            "recurring":[{"id":"r1","group_id":"g1","title":"Rent","ore":800001,"category":"Housing","day":1,"next_due":"2027-01-01",
                "paid_by":"m1","split":["m1","m2"],"weights":[],"created_at":"2026-11-30T10:05:00+00:00"}],
            "budgets":[{"id":"b1","group_id":"g1","category":"Groceries","ore":300000}]}]"#;
        let groups: Vec<Group> = serde_json::from_str(json).unwrap();
        let g = &groups[0];
        let rent = &g.recurring[0];
        assert_eq!((share_of(rent.ore, &rent.split, &rent.weights, "m1"), share_of(rent.ore, &rent.split, &rent.weights, "m2")), (400001, 400000));
        assert_eq!(share_of(rent.ore, &rent.split, &rent.weights, "someone else"), 0);
        assert!(g.kind == Kind::Household && g.members[1].user_id.is_none() && g.budgets[0].ore == 300000);
        let ids: Vec<String> = g.members.iter().map(|m| m.id.clone()).collect();
        assert_eq!(balances(&ids, g.expenses.iter()), vec![15000, -15000]);
        assert_eq!(name_of(&g.members, &g.expenses[0].paid_by), "Anna");
    }

    #[test]
    fn parses_danish_and_plain_amounts() {
        assert_eq!(parse_ore("123"), Some(12300));
        assert_eq!(parse_ore("123,45"), Some(12345));
        assert_eq!(parse_ore("123.45"), Some(12345));
        assert_eq!(parse_ore("12,5"), Some(1250));
        assert_eq!(parse_ore("1.234,56"), Some(123456));
        assert_eq!(parse_ore("1.234"), Some(123400));
        assert_eq!(parse_ore(" 1 234,56 "), Some(123456));
        assert_eq!(parse_ore(""), None);
        assert_eq!(parse_ore("-5,00"), None);
        assert_eq!(parse_ore("abc"), None);
    }

    #[test]
    fn formatting_round_trips() {
        assert_eq!(fmt_kr(123456), "1.234,56 kr");
        assert_eq!(fmt_kr(-5), "-0,05 kr");
        assert_eq!(parse_ore(&fmt_amount(123456789)), Some(123456789));
    }

    #[test]
    fn months_and_categories() {
        assert_eq!(shift_month("2026-12", -1), "2026-11");
        assert_eq!(shift_month("2026-01", -1), "2025-12");
        assert_eq!(shift_month("2026-12", 1), "2027-01");
        assert_eq!(shift_month("2026-03", -5), "2025-10");
        assert_eq!((month_name("2026-12"), month_name("2026-01-31"), month_name("junk")), ("December", "January", ""));
        assert_eq!(short_date("2026-12-07"), "7 Dec");
        let sums = by_category([("Dining", 100), ("Groceries", 250), ("Dining", 200), ("Travel", 0)].into_iter());
        assert_eq!(sums, vec![("Dining".to_string(), 300), ("Groceries".to_string(), 250)]);
    }

    #[test]
    fn shares_never_lose_an_ore() {
        assert_eq!(shares(1000, 3, &[]), vec![334, 333, 333]);
        assert_eq!(shares(100, 0, &[]), Vec::<i64>::new());
    }

    #[test]
    fn uneven_splits() {
        // Shares: 60 to 40, and 2 to 1 with an øre left over.
        assert_eq!(shares(100000, 2, &[60, 40]), vec![60000, 40000]);
        assert_eq!(shares(1000, 2, &[2, 1]), vec![667, 333]);
        // Exact amounts come back as typed; someone with nothing never gets the leftover øre.
        assert_eq!(shares(30000, 3, &[0, 12550, 17450]), vec![0, 12550, 17450]);
        assert_eq!(shares(100, 3, &[0, 1, 1]), vec![0, 50, 50]);
        assert_eq!(shares(101, 3, &[0, 1, 1]), vec![0, 51, 50]);
        // Weights that do not fit the people are ignored rather than losing money.
        assert_eq!(shares(1000, 2, &[5]), vec![500, 500]);

        let mut dinner = expense(90000, "Anna", &["Anna", "Ben"]);
        dinner.weights = vec![2, 1];
        let members: Vec<String> = ["Anna", "Ben"].iter().map(|s| s.to_string()).collect();
        assert_eq!(balances(&members, [dinner].iter()), vec![30000, -30000]);
    }

    #[test]
    fn converts_foreign_amounts() {
        assert_eq!(convert(4500, "7,46"), Some(33570)); // 45,00 EUR
        assert_eq!(convert(4500, "7.4605"), Some(33572)); // 335,7225 rounds down
        assert_eq!(convert(150000, "0,05"), Some(7500)); // 1.500 JPY
        assert_eq!(convert(100, "7,455"), Some(746)); // half an øre rounds up
        assert_eq!((convert(100, ""), convert(100, "abc"), convert(100, "-7")), (None, None, None));
    }

    #[test]
    fn searches_and_exports() {
        let anna = Member { id: "a".into(), name: "Anna".into(), user_id: None, phone: None };
        let ben = Member { id: "b".into(), name: "Ben".into(), user_id: None, phone: None };
        let mut paint = expense(30001, "a", &["a", "b"]);
        (paint.title, paint.category, paint.date) = ("=Bauhaus \"paint\"".into(), "Shopping".into(), "2026-04-12".into());
        let members = [anna, ben];
        assert!(matches(&paint, &members, "") && matches(&paint, &members, "bauhaus APRIL") && matches(&paint, &members, "anna shop"));
        assert!(!matches(&paint, &members, "bauhaus may"));

        let g = Group { members: members.to_vec(), expenses: vec![paint], ..Default::default() };
        assert_eq!(csv(&g), "\u{feff}Date;What;Category;Amount;Paid by;Split;Repayment\r\n\
            2026-04-12;\"'=Bauhaus \"\"paint\"\"\";\"Shopping\";300,01;\"Anna\";\"Anna 150,01, Ben 150,00\";\r\n");
    }

    #[test]
    fn counts_with_dates() {
        assert_eq!((day_number("1970-01-01"), day_number("2026-10-28"), day_number("2024-02-29")), (Some(0), Some(20754), Some(19782)));
        assert_eq!((day_number("2026-13-01"), day_number("junk"), day_number("2026-12-1")), (None, None, None));
        // There and back for every day of 30 years, leap days and all.
        for day in 10_000..21_000 {
            assert_eq!(day_number(&date_of(day)), Some(day));
        }
        assert_eq!((date_of(20754), date_of(19782), date_of(19783)), ("2026-10-28".into(), "2024-02-29".into(), "2024-03-01".into()));
        // 28 October 2026 was a Wednesday, 20 December 2026 is a Sunday.
        assert_eq!((weekday(20754), WEEKDAYS[weekday(day_number("2026-12-20").unwrap())]), (2, "Sun"));
    }

    #[test]
    fn hours_and_pay() {
        let shift = |start: &str, end: &str, break_min: i64| Shift {
            start_min: parse_time(start).unwrap(), end_min: parse_time(end).unwrap(), break_min, ..Default::default()
        };
        assert_eq!(shift("10:00", "15:00", 30).minutes(), 270);
        assert_eq!(shift("22:00", "02:15", 0).minutes(), 255); // past midnight
        assert_eq!(shift("10:00", "10:30", 45).minutes(), 0); // a break longer than the work is not negative pay
        assert_eq!((parse_time("09:30"), parse_time("09:30:00"), parse_time("24:00"), parse_time("9.30")), (Some(570), Some(570), None, None));
        assert_eq!((fmt_time(570), fmt_time(1440 + 135)), ("09:30".to_string(), "02:15".to_string()));
        assert_eq!((fmt_hours(270), fmt_hours(600), fmt_hours(265), fmt_hours(0)), ("4,5".into(), "10".into(), "4,42".into(), "0".into()));
        assert_eq!((pay(270, 15000), pay(10, 14950)), (67500, 2492)); // 24,9166 kr rounds to 24,92
    }

    #[test]
    fn pay_periods() {
        // From the 21st to the 20th: the period is paid in the month it ends.
        assert_eq!(period("2026-12", 21), ("2026-11-21".to_string(), "2026-12-20".to_string()));
        assert_eq!(period("2027-01", 21), ("2026-12-21".to_string(), "2027-01-20".to_string()));
        assert_eq!((pay_month("2026-12-20", 21), pay_month("2026-12-21", 21), pay_month("2026-11-21", 21)), ("2026-12".into(), "2027-01".into(), "2026-12".into()));
        // Calendar months, with the right last day.
        assert_eq!(period("2026-12", 1), ("2026-12-01".to_string(), "2026-12-31".to_string()));
        assert_eq!((period("2026-02", 1).1, period("2028-02", 1).1), ("2026-02-28".to_string(), "2028-02-29".to_string()));
        assert_eq!(pay_month("2026-12-31", 1), "2026-12");

        let work = |date: &str| Shift { date: date.into(), start_min: 600, end_min: 900, break_min: 30, ..Default::default() };
        let job = Job { hourly_ore: 15000, period_day: 21, shifts: vec![work("2026-11-21"), work("2026-12-20"), work("2026-12-21")], ..Default::default() };
        assert_eq!((job.month("2026-12"), job.month("2027-01"), job.month("2026-11")), ((540, 135000), (270, 67500), (0, 0)));
    }

    #[test]
    fn reads_jobs_from_supabase() {
        let json = r#"[{"id":"j1","user_id":"u1","name":"Workshop","hourly_ore":15000,"period_day":21,"timesheet":true,
            "sheet_name":"Anna","sheet_number":"1234","sheet_dept":"5610","created_at":"2026-12-18T10:00:00+00:00",
            "shifts":[{"id":"s1","job_id":"j1","date":"2026-12-18","start_min":600,"end_min":900,"break_min":30,"created_at":"2026-12-18T10:05:00+00:00"}]}]"#;
        let jobs: Vec<Job> = serde_json::from_str(json).unwrap();
        assert!(jobs[0].timesheet && jobs[0].period_day == 21 && jobs[0].shifts[0].minutes() == 270);
    }

    #[test]
    fn splits_then_settles_to_zero() {
        let members: Vec<String> = ["Anna", "Ben", "Carl"].iter().map(|s| s.to_string()).collect();
        let mut expenses = vec![expense(30000, "Anna", &["Anna", "Ben", "Carl"]), expense(6000, "Ben", &["Ben", "Carl"])];
        let bal = balances(&members, expenses.iter());
        assert_eq!(bal, vec![20000, -7000, -13000]);

        let payments = settle(&bal);
        assert_eq!(payments, vec![(2, 0, 13000), (1, 0, 7000)]);

        // Recording each payment as a settlement expense clears every balance.
        for (from, to, ore) in payments {
            expenses.push(expense(ore, &members[from], &[&members[to]]));
        }
        assert_eq!(balances(&members, expenses.iter()), vec![0, 0, 0]);
    }
}
