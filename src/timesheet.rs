//! The monthly timesheet an employer asks for: their Excel form, filled in from the work logged on a job.
//! An .xlsx file is a zip of XML files. Both are written here by hand, which keeps a spreadsheet library out of the app.
use crate::model::*;
use std::collections::BTreeMap;

/// The media type of an .xlsx file.
pub const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/// Fonts and borders, unchanged from the employer's form, plus one style of our own: 20, a date on a Sunday line.
const STYLES: &str = include_str!("timesheet_styles.xml");
const DAYS: [&str; 7] = ["Mandag", "Tirsdag", "Onsdag", "Torsdag", "Fredag", "Lørdag", "Søndag"];

const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const CONTENT_TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#;
const RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const WORKBOOK: &str = r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><bookViews><workbookView/></bookViews><sheets><sheet name="Ark1" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
const WORKBOOK_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
// Column widths, page setup and the merged name cell, as in the form.
const SHEET_START: &str = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetPr><pageSetUpPr fitToPage="1"/></sheetPr><sheetViews><sheetView tabSelected="1" workbookViewId="0"/></sheetViews><sheetFormatPr defaultColWidth="19.42578125" defaultRowHeight="18"/><cols><col min="1" max="1" width="19.42578125" style="1"/><col min="2" max="2" width="11.5703125" style="1" customWidth="1"/><col min="3" max="3" width="23.140625" style="1" customWidth="1"/><col min="4" max="4" width="13.5703125" style="1" customWidth="1"/><col min="5" max="5" width="23.5703125" style="1" customWidth="1"/><col min="6" max="16384" width="19.42578125" style="1"/></cols><sheetData>"#;
const SHEET_END: &str = r#"</sheetData><mergeCells count="1"><mergeCell ref="A1:C1"/></mergeCells><pageMargins left="0.75" right="0.75" top="0.43" bottom="0.24" header="0" footer="0"/><pageSetup paperSize="9" orientation="portrait"/></worksheet>"#;

/// The timesheet for one job's work from `from` to `to` (both yyyy-mm-dd, both included), as the bytes of an .xlsx file.
pub fn xlsx(job: &Job, from: &str, to: &str) -> Vec<u8> {
    let part = |xml: &str| format!("{HEAD}\n{xml}").into_bytes();
    zip(&[
        ("[Content_Types].xml", part(CONTENT_TYPES)),
        ("_rels/.rels", part(RELS)),
        ("xl/workbook.xml", part(WORKBOOK)),
        ("xl/_rels/workbook.xml.rels", part(WORKBOOK_RELS)),
        ("xl/styles.xml", STYLES.as_bytes().to_vec()),
        ("xl/worksheets/sheet1.xml", part(&format!("{SHEET_START}{}{SHEET_END}", rows(job, from, to)))),
    ])
}

/// A cell holding text. Names and numbers are typed by people, so anything XML would trip over is made harmless.
fn text(column: char, row: i64, style: u8, text: &str) -> String {
    if text.is_empty() {
        return format!(r#"<c r="{column}{row}" s="{style}"/>"#);
    }
    let safe: String = text.chars().filter(|c| !c.is_control() || *c == '\n').collect();
    let safe = safe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(r#"<c r="{column}{row}" s="{style}" t="inlineStr"><is><t xml:space="preserve">{safe}</t></is></c>"#)
}

fn number(column: char, row: i64, style: u8, value: impl std::fmt::Display) -> String {
    format!(r#"<c r="{column}{row}" s="{style}"><v>{value}</v></c>"#)
}

/// The rows of the sheet: the heading, one block of seven lines per week, the total and the footer.
fn rows(job: &Job, from: &str, to: &str) -> String {
    // One line per day: first start, last end and paid minutes. Two stretches of work on one day
    // become one line, with the gap between them counted as break.
    let mut worked = BTreeMap::<i64, (i64, i64, i64)>::new();
    for s in job.shifts.iter().filter(|s| from <= s.date.as_str() && s.date.as_str() <= to) {
        let Some(day) = day_number(&s.date) else { continue };
        let line = worked.entry(day).or_insert((s.start_min, s.end(), 0));
        *line = (line.0.min(s.start_min), line.1.max(s.end()), line.2 + s.minutes());
    }

    let first = day_number(from).unwrap_or(0);
    let last = day_number(to).unwrap_or(first).max(first);
    // The form has a block per week, Monday to Sunday. A period from the 21st to the 20th covers
    // five of them, or six when the 21st falls late in the week.
    let monday = first - weekday(first) as i64;
    let weeks = (last - monday) / 7 + 1;
    let day_month = |day: i64| {
        let date = date_of(day);
        format!("{}/{}", date[8..].trim_start_matches('0'), date[5..7].trim_start_matches('0'))
    };

    let mut out = format!(
        r#"<row r="1">{}{}{}{}{}</row><row r="2" ht="18.75" thickBot="1">{}{}{}{}{}</row><row r="3" ht="72.75" thickBot="1">{}{}{}{}{}</row>"#,
        text('A', 1, 15, &format!("Navn {}", job.sheet_name.trim())), text('B', 1, 16, ""), text('C', 1, 17, ""),
        text('D', 1, 7, &format!("Nr. {}", job.sheet_number.trim())), text('E', 1, 7, &format!("Afd.{}", job.sheet_dept.trim())),
        text('A', 2, 14, &format!("Lønperiode fra d. {} - {}", day_month(first), day_month(last))), text('B', 2, 8, ""), text('C', 2, 8, ""),
        text('D', 2, 8, ""), number('E', 2, 8, &date_of(last)[..4]),
        text('A', 3, 10, "Indtast dato, \narbejde fra og til \nsamt evt. pause, \nsom skal trækkes fra."), text('B', 3, 11, "Dato:"),
        text('C', 3, 11, "Fra kl. - til kl. "), text('D', 3, 12, "- pause"), text('E', 3, 13, "Timer med løn opgøres i hele kvarter.  Et kvarter = 0,25"),
    );

    let mut quarters = 0;
    for n in 0..weeks * 7 {
        let (row, day) = (4 + n, monday + n);
        // Borders: a Monday line has none on top (the line above closes it), a Sunday line a thick one below.
        let (style, date_style, height) = match n % 7 {
            0 => (3, 9, ""),
            6 => (8, 20, r#" ht="18.75" thickBot="1""#),
            _ => (2, 18, ""),
        };
        out += &format!(r#"<row r="{row}"{height}>{}"#, text('A', row, style, DAYS[(n % 7) as usize]));
        match worked.get(&day) {
            Some(&(start, end, minutes)) => {
                // The form counts pay in whole quarters of an hour.
                let day_quarters = (minutes + 7) / 15;
                quarters += day_quarters;
                let pause = end - start - minutes;
                // A date is the number of days since 30 December 1899 to Excel.
                out += &number('B', row, date_style, day + 25569);
                out += &text('C', row, style, &format!("{} - {}", fmt_time(start), fmt_time(end)).replace(':', "."));
                out += &text('D', row, style, &if pause > 0 { format!("{pause} min") } else { String::new() });
                out += &number('E', row, style, day_quarters as f64 / 4.0);
            }
            None => out += &['B', 'C', 'D', 'E'].map(|column| text(column, row, style, "")).concat(),
        }
        out += "</row>";
    }

    let total = 4 + weeks * 7;
    // The sum is a formula, as in the form, with its answer filled in for viewers that do not calculate.
    out += &format!(
        r#"<row r="{total}" ht="24" customHeight="1">{}<c r="E{total}" s="6"><f>SUM(E4:E{})</f><v>{}</v></c></row>"#,
        text('A', total, 1, "Timer i alt til udbetaling"), total - 1, quarters as f64 / 4.0,
    );
    out += &format!(r#"<row r="{}" ht="24" customHeight="1">{}{}</row>"#, total + 1, text('A', total + 1, 1, "Godkendt af:"),
        ['B', 'C', 'D', 'E'].map(|column| text(column, total + 1, 4, "")).concat());
    out += &format!(r#"<row r="{}">{}</row>"#, total + 2, text('A', total + 2, 5, "Mailes til timeloen.PV@autohuset-vestergaard.dk den 21. i måneden kl. 11.00"));
    out += &format!(r#"<row r="{}">{}</row>"#, total + 3, text('A', total + 3, 5, "Sæt din nærmeste chef på CC så han/hun kan godkende."));
    out
}

/// The checksum a zip file keeps of each file in it.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// A zip file of the given (name, contents) pairs, stored as they are: the files are small, and Excel reads them either way.
fn zip(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let (offset, size) = (out.len() as u32, data.len() as u32);
        // What a file's own header and its line in the directory share: zip version 2.0, no flags, not compressed,
        // time 00:00, date 1 January 1980, checksum, size packed, size unpacked, length of the name, no extras.
        let mut entry = Vec::new();
        for field in [20u16, 0, 0, 0, 0x21] {
            entry.extend(field.to_le_bytes());
        }
        for field in [crc32(data), size, size] {
            entry.extend(field.to_le_bytes());
        }
        entry.extend((name.len() as u16).to_le_bytes());
        entry.extend([0, 0]);

        out.extend(b"PK\x03\x04");
        out.extend(&entry);
        out.extend(name.as_bytes());
        out.extend(data);

        directory.extend(b"PK\x01\x02\x14\x00");
        directory.extend(&entry);
        directory.extend([0; 10]); // no comment, first disk, no attributes
        directory.extend(offset.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let (start, count) = (out.len() as u32, files.len() as u16);
    out.extend(&directory);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(date: &str, start: &str, end: &str, break_min: i64) -> Shift {
        Shift { date: date.into(), start_min: parse_time(start).unwrap(), end_min: parse_time(end).unwrap(), break_min, ..Default::default() }
    }

    #[test]
    fn fills_in_the_form() {
        let job = Job {
            sheet_name: "Anna <A&B>".into(), sheet_number: "1234".into(), sheet_dept: "5610".into(),
            shifts: vec![
                work("2026-11-20", "10:00", "15:00", 0), // the day before the period: left out
                work("2026-11-21", "10:00", "15:00", 30),
                work("2026-12-20", "08:00", "12:00", 0), // two stretches on the last day, a Sunday
                work("2026-12-20", "13:00", "16:10", 0),
                work("2026-12-21", "10:00", "15:00", 0), // the day after: left out
            ],
            ..Default::default()
        };
        let sheet = rows(&job, "2026-11-21", "2026-12-20");
        assert!(sheet.contains(">Navn Anna &lt;A&amp;B&gt;<") && sheet.contains(">Nr. 1234<") && sheet.contains(">Afd.5610<"));
        assert!(sheet.contains(">Lønperiode fra d. 21/11 - 20/12<") && sheet.contains(r#"<c r="E2" s="8"><v>2026</v></c>"#));
        // 21 November 2026 is a Saturday: the sixth line of the first week, row 9.
        assert!(sheet.contains(concat!(
            r#"<row r="9"><c r="A9" s="2" t="inlineStr"><is><t xml:space="preserve">Lørdag</t></is></c><c r="B9" s="18"><v>46347</v></c>"#,
            r#"<c r="C9" s="2" t="inlineStr"><is><t xml:space="preserve">10.00 - 15.00</t></is></c>"#,
            r#"<c r="D9" s="2" t="inlineStr"><is><t xml:space="preserve">30 min</t></is></c><c r="E9" s="2"><v>4.5</v></c></row>"#)));
        // 20 December is the Sunday that ends the fifth week, row 38: 08.00 to 16.10 with an hour's gap,
        // 7 hours 10 minutes, counted as 7,25.
        assert!(sheet.contains(r#"<c r="B38" s="20"><v>46376</v></c>"#) && sheet.contains(">08.00 - 16.10<") && sheet.contains(">60 min<"));
        assert!(sheet.contains(r#"<c r="E38" s="8"><v>7.25</v></c>"#));
        assert!(sheet.contains(r#"<c r="E39" s="6"><f>SUM(E4:E38)</f><v>11.75</v></c>"#) && sheet.contains(r#"<row r="42">"#) && !sheet.contains(r#"<row r="43">"#));
        // Nothing else is filled in.
        assert_eq!(sheet.matches("<v>").count(), 1 + 2 * 2 + 1);
    }

    #[test]
    fn a_sixth_week_when_the_period_needs_it() {
        // 21 March 2027 is a Sunday, so the period to 20 April touches six weeks; a night shift ends past midnight.
        let job = Job { shifts: vec![work("2027-03-21", "22:00", "02:00", 0)], ..Default::default() };
        let sheet = rows(&job, "2027-03-21", "2027-04-20");
        assert!(sheet.contains(r#"<c r="B10" s="20">"#) && sheet.contains(">22.00 - 02.00<") && sheet.contains(r#"<c r="D10" s="8"/>"#));
        assert!(sheet.contains(r#"<f>SUM(E4:E45)</f><v>4</v>"#) && sheet.contains(r#"<row r="49">"#));
    }

    #[test]
    fn zips() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let file = zip(&[("a.txt", b"hello".to_vec()), ("b/c.txt", vec![])]);
        // A 30-byte header, the name and the contents per file; then a 46-byte directory line and the name per file; then 22 bytes.
        assert_eq!(file.len(), (30 + 5 + 5) + (30 + 7) + (46 + 5) + (46 + 7) + 22);
        assert_eq!((&file[..4], &file[30..40]), (&b"PK\x03\x04"[..], &b"a.txthello"[..]));
        // The end of the file says where the directory starts, and its second line where b/c.txt starts.
        assert_eq!(file[file.len() - 6..file.len() - 2], 77u32.to_le_bytes());
        assert_eq!(file[77 + 51 + 42..77 + 51 + 46], 40u32.to_le_bytes());
        assert!(xlsx(&Job::default(), "2026-11-21", "2026-12-20").starts_with(b"PK\x03\x04"));
    }
}
