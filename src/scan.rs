//! Turns raw OCR text and product-lookup JSON into values for the expense form.
use crate::model::parse_ore;
use serde::Deserialize;

/// (name as it looks after `norm`, display name). Ambiguous words go last:
/// on a receipt "netto" can mean net amount and "spar" means "save".
const STORES: [(&str, &str); 17] = [
    ("365discount", "365discount"),
    ("coop365", "365discount"),
    ("superbrugsen", "SuperBrugsen"),
    ("daglibrugsen", "Dagli'Brugsen"),
    ("brugsen", "Brugsen"),
    ("kvickly", "Kvickly"),
    ("rema1000", "Rema 1000"),
    ("bilka", "Bilka"),
    ("fotex", "Føtex"),
    ("f0tex", "Føtex"), // OCR often reads Ø as a zero
    ("lidl", "Lidl"),
    ("meny", "Meny"),
    ("minkobmand", "Min Købmand"),
    ("lovbjerg", "Løvbjerg"),
    ("abclavpris", "ABC Lavpris"),
    ("netto", "Netto"),
    ("spar", "Spar"),
];

/// Most specific first: "at betale" is the amount due, "sum" can be anything.
const TOTAL_KEYS: [&str; 5] = ["atbetale", "total", "ialt", "belob", "sum"];

pub struct Receipt {
    pub store: Option<&'static str>,
    pub total: Option<i64>,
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
fn store(lines: &[String]) -> Option<&'static str> {
    [&lines[..lines.len().min(10)], lines]
        .iter()
        .find_map(|scope| STORES.iter().find(|(needle, _)| scope.iter().any(|l| has(l, needle))).map(|(_, name)| *name))
}

/// Last price-looking token on the line (digits with exactly two decimals), ignoring negatives.
fn amount(raw: &str) -> Option<i64> {
    raw.split_whitespace().rev().find_map(|token| {
        let t = token.trim_matches(|c: char| !c.is_ascii_digit() && c != '-');
        let sep = t.len().checked_sub(3)?;
        (!t.contains('-') && matches!(t.as_bytes()[sep], b',' | b'.')).then(|| parse_ore(t)).flatten()
    })
}

fn total(raw: &[&str], normed: &[String]) -> Option<i64> {
    let squashed: Vec<String> = normed.iter().map(|l| l.replace(' ', "")).collect();
    // "TOTAL INKL. MOMS" is the total; "MOMS I ALT" is only the VAT.
    let is_total = |line: &str, key: &str| {
        line.find(key).is_some_and(|at| !line[..at].contains("moms"))
            && !["subtotal", "rabat", "byttepenge", "retur"].iter().any(|not| line.contains(not))
    };
    TOTAL_KEYS
        .iter()
        .find_map(|key| raw.iter().zip(&squashed).filter(|(_, s)| is_total(s, key)).find_map(|(line, _)| amount(line)))
        // shortcut: with no total line we guess the largest amount, which is wrong for e.g. cash handed over.
        // The user confirms before saving; upgrade to a vision model when a backend exists.
        .or_else(|| raw.iter().filter_map(|line| amount(line)).max())
}

pub fn parse_receipt(text: &str) -> Receipt {
    let raw: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let normed: Vec<String> = raw.iter().map(|l| norm(l)).collect();
    Receipt { store: store(&normed), total: total(&raw, &normed) }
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

    fn check(text: &str, store: Option<&str>, total: Option<i64>) {
        let r = parse_receipt(text);
        assert_eq!((r.store, r.total), (store, total), "receipt:\n{text}");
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
    fn labels_products() {
        let found = r#"{"code":"3017620422003","product":{"brands":"Ferrero","product_name":"Nutella","quantity":"400 g"},"status":1}"#;
        assert_eq!(product_label(found).as_deref(), Some("Nutella · Ferrero · 400 g"));
        assert_eq!(product_label(r#"{"code":"5701027001019","status":0,"status_verbose":"product not found"}"#), None);
        assert_eq!(product_label("not json"), None);
    }
}
