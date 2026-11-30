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
}

/// A person in a group. `user_id` is set once they have joined with their own account.
#[derive(Clone, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub user_id: Option<String>,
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
    /// Member ids sharing the cost equally.
    pub split: Vec<String>,
    /// A repayment between two members: counts for balances, not for spending.
    pub settlement: bool,
    pub created_at: String,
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
}

pub fn name_of(members: &[Member], id: &str) -> String {
    members.iter().find(|m| m.id == id).map(|m| m.name.clone()).unwrap_or_default()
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

/// Equal split. Leftover øre go to the first people, so shares always sum to the total.
pub fn shares(ore: i64, n: usize) -> Vec<i64> {
    let n = n as i64;
    (0..n).map(|i| ore / n + (i < ore % n) as i64).collect()
}

/// Net position per member id, in `members` order: positive = gets money back, negative = owes.
pub fn balances<'a>(members: &[String], expenses: impl Iterator<Item = &'a Expense>) -> Vec<i64> {
    let mut bal = vec![0; members.len()];
    let pos = |name: &String| members.iter().position(|m| m == name);
    for e in expenses {
        if let Some(p) = pos(&e.paid_by) {
            bal[p] += e.ore;
        }
        for (who, share) in e.split.iter().zip(shares(e.ore, e.split.len())) {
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
            paid_by: paid_by.into(), split: split.iter().map(|s| s.to_string()).collect(), settlement: false,
            created_at: String::new(),
        }
    }

    #[test]
    fn reads_what_supabase_sends() {
        let json = r#"[{"id":"g1","name":"Our flat","kind":"household","invite_code":"c1","created_by":"u1","created_at":"2026-11-30T10:00:00+00:00",
            "members":[{"id":"m1","seq":1,"group_id":"g1","name":"Anna","user_id":"u1"},{"id":"m2","seq":2,"group_id":"g1","name":"Ben","user_id":null}],
            "expenses":[{"id":"e1","group_id":"g1","title":"Netto","ore":30000,"category":"Groceries","date":"2026-11-30",
                "paid_by":"m1","split":["m1","m2"],"settlement":false,"created_at":"2026-11-30T10:05:00+00:00"}]}]"#;
        let groups: Vec<Group> = serde_json::from_str(json).unwrap();
        let g = &groups[0];
        assert!(g.kind == Kind::Household && g.members[1].user_id.is_none());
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
    fn shares_never_lose_an_ore() {
        assert_eq!(shares(1000, 3), vec![334, 333, 333]);
        assert_eq!(shares(100, 0), Vec::<i64>::new());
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
