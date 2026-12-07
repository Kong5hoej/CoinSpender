//! Turns raw OCR text and product-lookup JSON into values for the expense form.
use serde::Deserialize;

/// (name as it looks after `norm`, display name, category). Ambiguous words go last:
/// on a receipt "netto" can mean net amount and "spar" means "save".
const STORES: [(&str, &str, &str); 32] = [
    ("365discount", "365discount", "Groceries"),
    ("coop365", "365discount", "Groceries"),
    ("superbrugsen", "SuperBrugsen", "Groceries"),
    ("daglibrugsen", "Dagli'Brugsen", "Groceries"),
    ("brugsen", "Brugsen", "Groceries"),
    ("kvickly", "Kvickly", "Groceries"),
    ("rema1000", "Rema 1000", "Groceries"),
    ("bilka", "Bilka", "Groceries"),
    ("fotex", "Føtex", "Groceries"),
    ("f0tex", "Føtex", "Groceries"), // OCR often reads Ø as a zero
    ("lidl", "Lidl", "Groceries"),
    ("meny", "Meny", "Groceries"),
    ("minkobmand", "Min Købmand", "Groceries"),
    ("lovbjerg", "Løvbjerg", "Groceries"),
    ("abclavpris", "ABC Lavpris", "Groceries"),
    ("7eleven", "7-Eleven", "Groceries"),
    ("matas", "Matas", "Health"),
    ("apotek", "Apotek", "Health"),
    ("circlek", "Circle K", "Transport"),
    ("q8", "Q8", "Transport"),
    ("shell", "Shell", "Transport"),
    ("dsb", "DSB", "Transport"),
    ("mcdonalds", "McDonald's", "Dining"),
    ("burgerking", "Burger King", "Dining"),
    ("ikea", "IKEA", "Shopping"),
    ("jysk", "JYSK", "Shopping"),
    ("silvan", "Silvan", "Shopping"),
    ("bauhaus", "Bauhaus", "Shopping"),
    ("haraldnyborg", "Harald Nyborg", "Shopping"),
    ("elgiganten", "Elgiganten", "Shopping"),
    ("netto", "Netto", "Groceries"),
    ("spar", "Spar", "Groceries"),
];

/// Most specific first: "at betale" is the amount due, "sum" can be anything.
/// The card lines come last: what went on the card is the total when no total line was readable.
const TOTAL_KEYS: [&str; 11] =
    ["atbetale", "total", "ialt", "belob", "sum", "dankort", "betalingskort", "mobilepay", "mastercard", "visa", "kort"];

/// Lines that mention a total but are not the amount paid.
const NOT_TOTAL: [&str; 7] = ["subtotal", "rabat", "byttepenge", "retur", "sparet", "bonus", "point"];

pub struct Receipt {
    /// (name, category)
    pub store: Option<(&'static str, &'static str)>,
    pub total: Option<i64>,
    /// yyyy-mm-dd
    pub date: Option<String>,
}

/// Lowercase, Danish letters folded to ASCII, everything else becomes a space.
fn norm(line: &str) -> String {
    let mut out = String::new();
    for c in line.to_lowercase().chars() {
        match c {
            'ø' => out.push('o'),
            'æ' => out.push_str("ae"),
            'å' => out.push('a'),
            c if c.is_ascii_alphanumeric() => out.push(c),
            _ => out.push(' '),
        }
    }
    out
}

/// Short names must be a whole word ("spar" is not in "sparet"); long ones may span words ("rema 1000").
fn has(line: &str, needle: &str) -> bool {
    if needle.len() <= 5 {
        line.split(' ').any(|w| w == needle)
    } else {
        line.replace(' ', "").contains(needle)
    }
}

/// The store name is normally in the header, so look there before trusting a match further down.
fn store(lines: &[String]) -> Option<(&'static str, &'static str)> {
    [&lines[..lines.len().min(10)], lines].iter().find_map(|scope| {
        STORES.iter().find(|(needle, ..)| scope.iter().any(|l| has(l, needle))).map(|(_, name, category)| (*name, *category))
    })
}

/// Every price on the line, left to right: digits, a comma or full stop, exactly two decimals.
/// OCR often puts a space next to the separator ("27, 95"), so one is allowed on either side.
/// Left out: negative amounts (discounts), percentages, and pieces of dates like 07.12.26.
fn prices(line: &str) -> Vec<i64> {
    let c: Vec<char> = line.chars().collect();
    let at = |i: usize| c.get(i).copied().unwrap_or('\n');
    let digit = |i: usize| at(i).is_ascii_digit();
    let sep = |i: usize| matches!(at(i), ',' | '.');
    let mut found = vec![];
    let mut i = 0;
    while i < c.len() {
        if !digit(i) {
            i += 1;
            continue;
        }
        let start = i;
        let mut whole = String::new();
        loop {
            while digit(i) {
                whole.push(c[i]);
                i += 1;
            }
            // A thousands group: "1.234,50".
            if at(i) == '.' && digit(i + 1) && digit(i + 2) && digit(i + 3) && (sep(i + 4) || (at(i + 4) == ' ' && sep(i + 5))) {
                i += 1;
            } else {
                break;
            }
        }
        let mut j = i + (at(i) == ' ') as usize;
        if !sep(j) {
            continue;
        }
        j += 1 + (at(j + 1) == ' ') as usize;
        let inside_number = start > 0 && (at(start - 1) == '-' || (start > 1 && sep(start - 1) && digit(start - 2)));
        let runs_on = digit(j + 2) || matches!(at(j + 2), '-' | '%') || (sep(j + 2) && digit(j + 3));
        if digit(j) && digit(j + 1) && !inside_number && !runs_on {
            if let Ok(kr) = whole.parse::<i64>() {
                found.push(kr * 100 + c[j].to_digit(10).unwrap_or(0) as i64 * 10 + c[j + 1].to_digit(10).unwrap_or(0) as i64);
            }
            i = j + 2;
        }
    }
    found
}

/// The amount a line is about: on a receipt that is the last price on it.
fn amount(line: &str) -> Option<i64> {
    prices(line).last().copied()
}

fn total(raw: &[&str], normed: &[String]) -> Option<i64> {
    // OCR mixes up l, I and 1, and O and 0 ("T0TAL", "1 ALT"), so both sides are compared with those folded together.
    let fold = |s: &str| s.replace(' ', "").replace(['l', '1'], "i").replace('0', "o");
    let folded: Vec<String> = normed.iter().map(|l| fold(l)).collect();
    // "TOTAL INKL. MOMS" is the total; "MOMS I ALT" is only the VAT.
    let is_total = |line: &str, key: &str| {
        line.find(&fold(key)).is_some_and(|at| !line[..at].contains("moms")) && !NOT_TOTAL.iter().any(|not| line.contains(&fold(not)))
    };
    // A right-aligned price sometimes lands on the line below its label.
    let amount_at = |i: usize| {
        amount(raw[i]).or_else(|| {
            let bare = normed.get(i + 1)?.split(' ').all(|w| w == "kr" || w == "dkk" || !w.contains(|c: char| c.is_ascii_alphabetic()));
            bare.then(|| amount(raw[i + 1])).flatten()
        })
    };
    TOTAL_KEYS
        .iter()
        .find_map(|key| (0..raw.len()).filter(|i| is_total(&folded[*i], key)).find_map(amount_at))
        // shortcut: with no total or card line we guess the largest amount, which is wrong for e.g. cash handed over.
        // The user confirms before saving; upgrade to a vision model when a backend exists.
        .or_else(|| raw.iter().filter_map(|line| amount(line)).max())
}

/// The first believable date in the text. Danish receipts write dd.mm.yy(yy), dd-mm-yyyy or dd/mm/yy;
/// some write yyyy-mm-dd. "Believable" is this year or last and not after `today`, which rules out
/// things that only look like dates (version numbers, expiry dates).
fn date(text: &str, today: &str) -> Option<String> {
    let this_year: u32 = today.get(..4)?.parse().ok()?;
    text.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '/'))).find_map(|token| {
        let parts = token.trim_matches(['.', '-', '/']).split(['.', '-', '/']);
        let parts: Vec<u32> = parts.map(|n| n.parse().ok().filter(|_| n.len() <= 4)).collect::<Option<_>>()?;
        let [a, b, c] = parts[..] else { return None };
        let (y, m, d) = if a > 31 { (a, b, c) } else { (if c < 100 { c + 2000 } else { c }, b, a) };
        let found = format!("{y:04}-{m:02}-{d:02}");
        ((1..=12).contains(&m) && (1..=31).contains(&d) && y + 1 >= this_year && found.as_str() <= today).then_some(found)
    })
}

/// `today` is yyyy-mm-dd.
pub fn parse_receipt(text: &str, today: &str) -> Receipt {
    let raw: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let normed: Vec<String> = raw.iter().map(|l| norm(l)).collect();
    Receipt { store: store(&normed), total: total(&raw, &normed), date: date(text, today) }
}

#[derive(Deserialize)]
struct Lookup {
    product: Option<Product>,
}

#[derive(Deserialize)]
struct Product {
    product_name: Option<String>,
    brands: Option<String>,
    quantity: Option<String>,
}

/// Open Food Facts response -> "Nutella · Ferrero · 400 g", or None when the product is unknown.
pub fn product_label(json: &str) -> Option<String> {
    let p = serde_json::from_str::<Lookup>(json).ok()?.product?;
    let parts = [p.product_name.filter(|n| !n.is_empty())?, p.brands.unwrap_or_default(), p.quantity.unwrap_or_default()];
    Some(parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Receipt {
        parse_receipt(text, "2026-12-07")
    }

    fn check(text: &str, store: Option<&str>, total: Option<i64>) {
        let r = read(text);
        assert_eq!((r.store.map(|s| s.0), r.total), (store, total), "receipt:\n{text}");
    }

    #[test]
    fn reads_store_and_total() {
        check(
            "NETTO\nSalling Group A/S\nMÆLK LET 1L   12,95\nRUGBRØD   18,00\nRABAT   -3,00\n\
             SUBTOTAL   27,95\nTOTAL   27,95\nDANKORT   27,95\nMOMS UDGØR   5,59",
            Some("Netto"),
            Some(2795),
        );
        check(
            "REMA 1000\nDu har sparet 12,00\nBANANER 9,50\nAT BETALE 109,50\nKontant 200,00\nByttepenge 90,50",
            Some("Rema 1000"),
            Some(10950),
        );
        check("F0TEX\nOKSEKØD 89,95\nI ALT 1.234,50 kr", Some("Føtex"), Some(123450));
        check("Dagli'Brugsen Ørsted\nTOTAL INKL. MOMS 45,00\nMOMS I ALT 9,00", Some("Dagli'Brugsen"), Some(4500));
    }

    #[test]
    fn ambiguous_words_do_not_pick_the_wrong_store() {
        check("LIDL Danmark K/S\nÆBLER 15,00\nTOTAL 15,00\nMoms% Netto Moms Brutto\n25 12,00 3,00 15,00", Some("Lidl"), Some(1500));
        check("Bilka Odense\nSPAR 10,00\nTOTAL 90,00", Some("Bilka"), Some(9000));
    }

    #[test]
    fn unknown_receipt_falls_back_to_largest_amount() {
        check("Kiosken\nKaffe 25,00\nKage 30,00\ntlf 12345678", None, Some(3000));
        check("ulæseligt", None, None);
    }

    #[test]
    fn survives_what_ocr_does_to_a_receipt() {
        // Misread letters in the label, a space inside the price, "kr" glued on.
        check("NETTO\nMÆLK 12,95\nT0TAL 27, 95", Some("Netto"), Some(2795));
        check("Kvickly\nBRØD 18,00\n1 ALT DKK 1.018 ,00kr", Some("Kvickly"), Some(101800));
        // The price slipped onto the line below the label.
        check("Meny\nOST 45,00\nAT BETALE\n45,00 kr\nMOMS UDGØR 9,00", Some("Meny"), Some(4500));
        // No readable total line: what went on the card beats the cash handed over.
        check("Kiosk\nKaffe 25,00\nKontant 100,00\nT@T#L 25,00\nDANKORT 25,00", None, Some(2500));
        // Things that look like totals or prices but are not.
        check("Bilka\nDu har sparet i alt 40,00\nBonus i alt 12,00\nVARE 30,00\nTOTAL 30,00", Some("Bilka"), Some(3000));
        check("Lidl\n07.12.26 14:32\nMoms 25,00% 4,00\nRabat 5,00-\nÆBLER 20,00", Some("Lidl"), Some(2000));
    }

    #[test]
    fn reads_the_date_and_category() {
        assert_eq!(read("NETTO\nDato: 05.12.2026 kl. 14:32\nTOTAL 10,00").date.as_deref(), Some("2026-12-05"));
        assert_eq!(read("Føtex 03-01-26 12:00").date.as_deref(), Some("2026-01-03"));
        assert_eq!(read("Kvittering 2025-12-31").date.as_deref(), Some("2025-12-31"));
        // Version numbers, phone numbers and dates in the future are not the purchase date.
        assert_eq!(read("v1.2.3\nTlf 12.34.56.78\nGyldig til 31.12.2027\n08.12.2026").date, None);
        assert_eq!(read("Garanti til 31.12.2027\nKøbt 01.12.2026").date.as_deref(), Some("2026-12-01"));
        assert_eq!(read("MATAS\nShampoo 39,95").store, Some(("Matas", "Health")));
        assert_eq!(read("Circle K Danmark\nBlyfri 95 412,10").store, Some(("Circle K", "Transport")));
    }

    #[test]
    fn labels_products() {
        let found = r#"{"code":"3017620422003","product":{"brands":"Ferrero","product_name":"Nutella","quantity":"400 g"},"status":1}"#;
        assert_eq!(product_label(found).as_deref(), Some("Nutella · Ferrero · 400 g"));
        assert_eq!(product_label(r#"{"code":"5701027001019","status":0,"status_verbose":"product not found"}"#), None);
        assert_eq!(product_label("not json"), None);
    }
}
