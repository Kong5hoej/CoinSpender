//! Danish income tax for a wage earner: the year's tax, what to check on a forskudsopgørelse, and reading
//! one saved from skat.dk. No browser APIs in here, so `cargo test` covers it.
//! Amounts are øre; percentages are hundredths (25,06 % = 2506), which is what `parse_ore` gives for "25,06".
use crate::model::{fmt_kr, parse_ore};

const KR: i64 = 100;
const AM: i64 = 800;
const BUND: i64 = 1201;
/// Mellemskat and topskat are 7,5 % each; toptopskat is 5 %.
const STEP_RATES: [i64; 3] = [750, 750, 500];
/// Skatteloft: bundskat, mellemskat and kommuneskat together stop here. Kirkeskat, topskat and toptopskat come on top.
const CEILING: i64 = 4457;
const UNION_MAX: i64 = 7_000 * KR;

/// What changes from year to year. Sources, read 2026-12-15: svmn.dk "Satser og beløbsgrænser"
/// (personskatteloven, ligningsloven) and skat.dk's kørselsfradrag page.
pub struct Rates {
    pub year: &'static str,
    personfradrag: i64,
    /// Income after AM-bidrag where mellemskat, topskat and toptopskat start.
    steps: [i64; 3],
    /// Beskæftigelsesfradrag is 12,75 % of pay up to this.
    employment_max: i64,
    /// Jobfradrag is 4,5 % of pay above the floor, up to the maximum.
    job_floor: i64,
    job_max: i64,
    /// Kørselsfradrag in øre per km: from 25 to 120 km a day, and beyond.
    km: [i64; 2],
    /// Interest income below this is left out of mellemskat and up.
    capital_floor: i64,
}

/// Add a year here when Skatteministeriet publishes it. 2027 is as published in autumn 2026; a freeze of the limits was
/// being discussed then, so check it again before relying on it.
pub const RATES: [Rates; 2] = [
    Rates {
        year: "2026", personfradrag: 54_100 * KR, steps: [641_200 * KR, 777_900 * KR, 2_592_700 * KR],
        employment_max: 63_300 * KR, job_floor: 235_200 * KR, job_max: 3_100 * KR, km: [317, 159], capital_floor: 55_000 * KR,
    },
    Rates {
        year: "2027", personfradrag: 55_700 * KR, steps: [659_900 * KR, 800_500 * KR, 2_668_200 * KR],
        employment_max: 65_200 * KR, job_floor: 242_100 * KR, job_max: 3_200 * KR, km: [244, 122], capital_floor: 56_600 * KR,
    },
];

/// The rates for a year; the newest known ones for a year not in the table.
pub fn rates(year: &str) -> &'static Rates {
    RATES.iter().find(|r| r.year == year).unwrap_or(&RATES[RATES.len() - 1])
}

/// One year's figures, as on a forskudsopgørelse.
#[derive(Clone, Default)]
pub struct Forskud {
    /// Pay before AM-bidrag (felt 201).
    pub pay: i64,
    /// Income without AM-bidrag: pension, dagpenge, SU.
    pub other: i64,
    pub interest_in: i64,
    pub interest_out: i64,
    /// Kørselsfradrag (felt 417).
    pub commute: i64,
    /// Fagforening (felt 458) and a-kasse (felt 439).
    pub union: i64,
    pub akasse: i64,
    pub other_deductions: i64,
    /// Kommuneskat and kirkeskat in hundredths of a percent.
    pub kommune: i64,
    pub kirke: i64,
}

pub struct Tax {
    /// AM-bidrag, taken from the pay before anything else.
    pub am: i64,
    /// Everything else: what A-skat is withheld towards.
    pub income: i64,
}

fn pct(amount: i64, rate: i64) -> i64 {
    amount * rate / 10_000
}

/// shortcut: a single wage earner. Left out: a spouse's unused allowances, shares, own business, property,
/// deductible pension payments, and the extra allowances for seniors and single parents.
/// Add them when someone's real forskudsopgørelse shows a different tax than this.
pub fn tax(r: &Rates, f: &Forskud) -> Tax {
    let am = pct(f.pay, AM);
    let personal = f.pay - am + f.other;
    let capital = f.interest_in - f.interest_out;
    let employment = pct(f.pay, 1275).min(r.employment_max) + pct((f.pay - r.job_floor).max(0), 450).min(r.job_max);
    let taxable = personal + capital - employment - f.commute - f.union.min(UNION_MAX) - f.akasse - f.other_deductions;
    let high = personal + (capital - r.capital_floor).max(0);
    let over = |step: usize| (high - r.steps[step]).max(0);
    let state = pct(personal + capital.max(0), BUND) + (0..3).map(|step| pct(over(step), STEP_RATES[step])).sum::<i64>();
    let local = f.kommune + f.kirke;
    // Off the tax itself: the personfradrag at the rates it saves, 8 % of the first 50.000 kr of net interest paid,
    // and whatever the skatteloft cuts.
    let relief = pct(r.personfradrag, BUND + local)
        + pct((-capital).clamp(0, 50_000 * KR), 800)
        + pct(over(0), (BUND + STEP_RATES[0] + f.kommune - CEILING).max(0));
    Tax { am, income: (state + pct(taxable, local) - relief).max(0) }
}

/// Kørselsfradrag for a year, from the km driven to work and back each day. The first 24 km a day give nothing.
pub fn commute(r: &Rates, km_a_day: i64, days: i64) -> i64 {
    days * ((km_a_day.min(120) - 24).max(0) * r.km[0] + (km_a_day - 120).max(0) * r.km[1])
}

/// A figure for the months so far, stretched to the whole year.
/// shortcut: assumes every month is alike, so a bonus or holiday pay in the months so far overstates the year.
pub fn full_year(so_far: i64, months: i64) -> i64 {
    so_far * 12 / months.clamp(1, 12)
}

/// What is worth changing on the forskudsopgørelse. `on_track` is the pay the year is heading for and `drive` the
/// kørselsfradrag the commute gives; 0 = not known.
pub fn advice(r: &Rates, f: &Forskud, on_track: i64, drive: i64) -> Vec<String> {
    let now = tax(r, f).income;
    let mut tips = vec![];
    // Within 2 % the tax card is close enough.
    if on_track > 0 && (on_track - f.pay).abs() * 50 > f.pay {
        let gap = tax(r, &Forskud { pay: on_track, ..f.clone() }).income - now;
        tips.push(format!(
            "You are on track to earn {} this year, but the forskudsopgørelse says {}. Change felt 201, or expect {} of about {}.",
            fmt_kr(on_track), fmt_kr(f.pay), if gap > 0 { "a restskat" } else { "a refund" }, fmt_kr(gap.abs()),
        ));
    }
    if drive > f.commute {
        let saved = now - tax(r, &Forskud { commute: drive, ..f.clone() }).income;
        tips.push(format!(
            "Your commute gives a kørselsfradrag of {}, but {} is entered. Put it in felt 417: about {} less tax a year.",
            fmt_kr(drive), fmt_kr(f.commute), fmt_kr(saved),
        ));
    } else if f.commute == 0 {
        tips.push("No kørselsfradrag entered. With more than 12 km to work, fill in your commute above to see what it is worth.".into());
    }
    if f.union == 0 && f.akasse == 0 {
        tips.push("No fagforening or a-kasse fee entered (felt 458 and 439). Both are deductible if you pay them.".into());
    }
    if f.union > UNION_MAX {
        tips.push(format!("Only {} of a fagforening fee is deductible; the rest of your {} gives nothing.", fmt_kr(UNION_MAX), fmt_kr(f.union)));
    }
    if f.interest_out == 0 {
        tips.push("No interest entered. Interest on a bank loan, a mortgage or a student loan is deductible (felt 481, 483 and 489).".into());
    }
    let high = f.pay - pct(f.pay, AM) + f.other - r.steps[0];
    if high > 0 {
        tips.push(format!(
            "{} of your income is above the mellemskat limit and taxed 7,5 % extra. Pension paid through your employer comes off that part first.",
            fmt_kr(high),
        ));
    }
    tips
}

/// (form field, what it is called, Skat's field numbers, words to look for when no number is printed).
const FIELDS: [(&str, &str, &[&str], &[&str]); 8] = [
    ("pay", "pay", &["201"], &["lønindkomst"]),
    ("commute", "kørselsfradrag", &["417"], &["kørselsfradrag", "befordring"]),
    ("union", "fagforening", &["458"], &["fagligt kontingent"]),
    ("akasse", "a-kasse", &["439"], &["a-kasse"]),
    ("interest_out", "interest paid", &["481", "483", "489"], &["renteudgifter"]),
    ("interest_in", "interest earned", &[], &["renteindtægter"]),
    ("kommune", "kommuneskat", &[], &["kommuneskat"]),
    ("kirke", "kirkeskat", &[], &["kirkeskat"]),
];

/// Finds the figures in the text of a forskudsopgørelse saved from skat.dk: (form field, its name, value).
/// A line counts when it carries Skat's field number or the field's name; the value is the last number on it,
/// or for a tax rate the first one that can be a percentage.
/// shortcut: written from Skat's field numbers, not from a real file. The person checks every figure before it
/// is used; tune FIELDS when a real forskudsopgørelse reads wrong.
pub fn read_forskud(text: &str) -> Vec<(&'static str, &'static str, i64)> {
    let digits = |token: &str| token.trim_matches(|c: char| !c.is_ascii_digit()).to_string();
    let lines: Vec<(String, Vec<String>)> =
        text.lines().map(|l| l.to_lowercase()).map(|l| (l.clone(), l.split_whitespace().map(digits).collect())).collect();
    let value = |tokens: &[String], skip: Option<usize>, percent: bool| {
        let mut numbers = tokens.iter().enumerate().filter(|(i, _)| Some(*i) != skip).filter_map(|(_, t)| parse_ore(t));
        if percent { numbers.find(|n| (1..=10_000).contains(n)) } else { numbers.last() }
    };
    FIELDS.iter().filter_map(|(key, name, numbers, words)| {
        let percent = matches!(*key, "kommune" | "kirke");
        // Each field number counts once, on the first line that has it, so a repeated summary is not added twice.
        let by_number: Vec<i64> = numbers.iter().filter_map(|number| {
            lines.iter().find_map(|(_, tokens)| value(tokens, Some(tokens.iter().position(|t| t == number)?), percent))
        }).collect();
        let found = if by_number.is_empty() {
            lines.iter().filter(|(line, _)| words.iter().any(|word| line.contains(word))).find_map(|(_, tokens)| value(tokens, None, percent))?
        } else {
            by_number.iter().sum()
        };
        Some((*key, *name, found))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn earner(pay_kr: i64, kommune: i64) -> Forskud {
        Forskud { pay: pay_kr * KR, kommune, ..Default::default() }
    }

    #[test]
    fn taxes_an_ordinary_and_a_high_pay() {
        let r = rates("2026");
        // 500.000 kr at 25 %: bundskat 55.246 + kommuneskat 98.400 - personfradrag 20.022,41.
        let t = tax(r, &earner(500_000, 2500));
        assert_eq!((t.am, t.income), (4_000_000, 13_362_359));
        // 1.000.000 kr at 26 %: mellemskat and topskat apply, and the skatteloft takes 0,94 % off the mellemskat part.
        assert_eq!(tax(r, &earner(1_000_000, 2600)).income, 34_081_137);
        // Kirkeskat is outside the skatteloft: 1 % of the taxable 853.600 minus 1 % of the personfradrag.
        let church = Forskud { kirke: 100, ..earner(1_000_000, 2600) };
        assert_eq!(tax(r, &church).income, 34_081_137 + 853_600 - 54_100);
        // Nobody is taxed below zero.
        assert_eq!(tax(r, &earner(30_000, 2500)).income, 0);
    }

    #[test]
    fn deductions_are_worth_what_skat_says() {
        let r = rates("2026");
        let base = tax(r, &earner(500_000, 2500)).income;
        // Interest paid: the kommuneskat rate plus 8 %, so 33 % here.
        let loan = Forskud { interest_out: 30_000 * KR, ..earner(500_000, 2500) };
        assert_eq!(base - tax(r, &loan).income, 990_000);
        // Only 7.000 kr of a fagforening fee counts.
        let union = Forskud { union: 9_000 * KR, ..earner(500_000, 2500) };
        assert_eq!(base - tax(r, &union).income, 175_000);
        // 60 km a day: 36 km count, at 3,17 kr in 2026 and 2,44 kr in 2027. Beyond 120 km the rate halves.
        assert_eq!(commute(r, 60, 216), 2_464_992);
        assert_eq!(commute(rates("2027"), 60, 216), 1_897_344);
        assert_eq!(commute(r, 130, 1), 96 * 317 + 10 * 159);
        assert_eq!(commute(r, 20, 216), 0);
        assert_eq!(rates("2031").year, "2027");
        assert_eq!((full_year(300_000, 6), full_year(100, 0)), (600_000, 1200));
    }

    #[test]
    fn advises() {
        let r = rates("2026");
        let mut f = earner(500_000, 2500);
        let tips = advice(r, &f, 560_000 * KR, commute(r, 60, 216));
        assert!(tips[0].contains("a restskat") && tips[1].contains("felt 417") && tips.len() == 4, "{tips:?}");
        // Everything in order: nothing to say.
        (f.commute, f.union, f.interest_out) = (25_000 * KR, 5_000 * KR, 1_000 * KR);
        assert!(advice(r, &f, 505_000 * KR, commute(r, 60, 216)).is_empty());
        f.pay = 900_000 * KR;
        assert!(advice(r, &f, 0, 0)[0].starts_with("186.800,00 kr of your income"));
    }

    #[test]
    fn reads_a_forskudsopgorelse() {
        let text = "Forskudsopgørelse 2026\nLønindkomst (201) 450.000\nKørselsfradrag 417: 12.500 kr.\nFagligt kontingent 458 5.400\n\
            Bidrag til A-kasse 6.000\nRenteudgifter realkredit 483 20.000\nRenteudgifter bank 481 4.000\nI alt felt 483 20.000\n\
            Kommuneskat 25,10 % af 300.000\nKirkeskat\n0,87 %";
        assert_eq!(read_forskud(text), vec![
            ("pay", "pay", 45_000_000), ("commute", "kørselsfradrag", 1_250_000), ("union", "fagforening", 540_000),
            ("akasse", "a-kasse", 600_000), ("interest_out", "interest paid", 2_400_000), ("kommune", "kommuneskat", 2510),
        ]);
        assert!(read_forskud("Kære Anna\nTak for din henvendelse.").is_empty());
    }
}
