//! Tables from Excel workbooks and CSV files. Only the values are read, up to a
//! limit, and nothing in a file is ever run.
use flate2::read::DeflateDecoder;
use std::{
    collections::HashMap,
    io::{self, Read, Seek, SeekFrom},
};

pub(super) const ROWS: usize = 2_000;
const COLUMNS: usize = 60;
const SHEETS: usize = 20;
/// Unpacked, for each part of a workbook.
const PART: u64 = 24 * 1024 * 1024;
const LETTERS: usize = 400;

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Table {
    pub(super) rows: Vec<Row>,
    /// Characters in the longest cell of each column.
    pub(super) widths: Vec<usize>,
    pub(super) sheets: usize,
    pub(super) cut: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Row {
    /// The name of a sheet, above its cells.
    Sheet(String),
    /// The number in the file, and the cells.
    Cells(usize, Vec<String>),
}

impl Table {
    fn push(&mut self, number: usize, cells: Vec<String>) -> bool {
        if self.rows.len() >= ROWS {
            self.cut = true;
            return false;
        }
        self.widths.resize(self.widths.len().max(cells.len()), 0);
        for (width, cell) in self.widths.iter_mut().zip(&cells) {
            *width = (*width).max(cell.chars().count());
        }
        self.rows.push(Row::Cells(number, cells));
        true
    }
}

/// One line of text for a cell.
fn tidy(text: &str) -> String {
    let text = text.trim().chars().take(LETTERS);
    text.map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Values between commas, semicolons or tabs, whichever the first line has most of.
pub(super) fn separated(text: &str, tabs: bool) -> Table {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let first = text.lines().next().unwrap_or_default();
    let count = |mark: char| first.matches(mark).count();
    let mark = match tabs {
        true => '\t',
        false if count(';') > count(',') => ';',
        false => ',',
    };
    let mut table = Table::default();
    let (mut cells, mut cell, mut quoted) = (Vec::new(), String::new(), false);
    let mut number = 1;
    let mut letters = text.chars().peekable();
    loop {
        let letter = letters.next();
        match letter {
            Some('"') if quoted && letters.peek() == Some(&'"') => {
                letters.next();
                cell.push('"');
            }
            Some('"') if quoted || cell.is_empty() => quoted = !quoted,
            Some(c) if quoted => cell.push(c),
            Some('\r') => {}
            Some(c) if c != mark && c != '\n' => cell.push(c),
            end => {
                if cells.len() < COLUMNS {
                    cells.push(tidy(&cell));
                }
                cell.clear();
                if end == Some(mark) {
                    continue;
                }
                let last = end.is_none() && cells.iter().all(String::is_empty);
                if !last && !table.push(number, std::mem::take(&mut cells)) {
                    break;
                }
                number += 1;
                if end.is_none() {
                    break;
                }
            }
        }
    }
    table
}

fn broken() -> io::Error {
    io::Error::other("This workbook is damaged or has a password")
}

/// The parts of a ZIP file by name, with their place and size.
struct Archive<F> {
    file: F,
    parts: HashMap<String, (u64, u64, u16)>,
}

impl<F: Read + Seek> Archive<F> {
    fn open(mut file: F) -> io::Result<Self> {
        let size = file.seek(SeekFrom::End(0))?;
        let tail = size.min(66_000);
        file.seek(SeekFrom::Start(size - tail))?;
        let mut end = Vec::new();
        file.by_ref().take(tail).read_to_end(&mut end)?;
        let at = end.windows(4).rposition(|word| word == b"PK\x05\x06");
        let record = at.and_then(|at| end.get(at..at + 22)).ok_or_else(broken)?;
        let (length, start) = (word(record, 12)?, word(record, 16)?);
        if u64::from(start) + u64::from(length) > size || length > 8 << 20 {
            return Err(broken());
        }
        file.seek(SeekFrom::Start(start.into()))?;
        let mut list = vec![0; length as usize];
        file.read_exact(&mut list)?;
        let mut parts = HashMap::new();
        let mut rest = &list[..];
        while rest.starts_with(b"PK\x01\x02") {
            let half = |at| half(rest, at).map(usize::from);
            let (name, extra, note) = (half(28)?, half(30)?, half(32)?);
            let path = rest.get(46..46 + name).ok_or_else(broken)?;
            let place = (
                word(rest, 42)?.into(),
                word(rest, 20)?.into(),
                half(10)? as u16,
            );
            parts.insert(String::from_utf8_lossy(path).into_owned(), place);
            rest = rest.get(46 + name + extra + note..).ok_or_else(broken)?;
        }
        Ok(Self { file, parts })
    }

    /// The text of one part, up to a limit. None if there is no such part.
    fn text(&mut self, name: &str) -> io::Result<Option<String>> {
        let Some(&(start, size, method)) = self.parts.get(name) else {
            return Ok(None);
        };
        self.file.seek(SeekFrom::Start(start))?;
        let mut head = [0; 30];
        self.file.read_exact(&mut head)?;
        if !head.starts_with(b"PK\x03\x04") {
            return Err(broken());
        }
        let skip = i64::from(half(&head, 26)?) + i64::from(half(&head, 28)?);
        self.file.seek(SeekFrom::Current(skip))?;
        let packed = self.file.by_ref().take(size);
        let mut bytes = Vec::new();
        match method {
            0 => packed.take(PART).read_to_end(&mut bytes)?,
            8 => DeflateDecoder::new(packed)
                .take(PART)
                .read_to_end(&mut bytes)?,
            _ => return Err(broken()),
        };
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }
}

fn half(bytes: &[u8], at: usize) -> io::Result<u16> {
    let bytes = bytes.get(at..at + 2).ok_or_else(broken)?;
    Ok(u16::from_le_bytes(bytes.try_into().unwrap()))
}

fn word(bytes: &[u8], at: usize) -> io::Result<u32> {
    let bytes = bytes.get(at..at + 4).ok_or_else(broken)?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}

enum Token<'a> {
    /// The name, the attributes and whether it ends right away.
    Open(&'a str, &'a str, bool),
    Close(&'a str),
    Text(&'a str),
}

/// Walks through XML that may stop in the middle, because only its start is read.
struct Xml<'a>(&'a str);

impl<'a> Iterator for Xml<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        fn local(name: &str) -> &str {
            name.rsplit(':').next().unwrap_or(name)
        }
        loop {
            let start = self.0.find('<')?;
            if start > 0 {
                let (text, rest) = self.0.split_at(start);
                self.0 = rest;
                return Some(Token::Text(text));
            }
            if let Some(rest) = self.0.strip_prefix("<!--") {
                self.0 = &rest[rest.find("-->")? + 3..];
                continue;
            }
            let end = self.0.find('>')?;
            let tag = &self.0[1..end];
            self.0 = &self.0[end + 1..];
            if tag.starts_with(['?', '!']) {
                continue;
            }
            if let Some(name) = tag.strip_prefix('/') {
                return Some(Token::Close(local(name.trim())));
            }
            let (tag, empty) = match tag.strip_suffix('/') {
                Some(tag) => (tag, true),
                None => (tag, false),
            };
            let (name, rest) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
            return Some(Token::Open(local(name), rest, empty));
        }
    }
}

/// The value of an attribute, whose name includes its prefix.
fn attribute(all: &str, name: &str) -> Option<String> {
    let mut rest = all;
    loop {
        let (key, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, next) = after[1..].split_once(quote)?;
        if key.trim() == name {
            return Some(plain(value));
        }
        rest = next;
    }
}

/// Text with `&amp;` and the like turned back into letters.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find(';').filter(|end| *end < 12);
        let letter = end.and_then(|end| {
            let name = &rest[1..end];
            match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let number = name.strip_prefix('#')?;
                    let number = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(number)
                }
            }
        });
        match (letter, end) {
            (Some(letter), Some(end)) => {
                out.push(letter);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// Texts that cells share. Phonetic hints above Japanese text are left out.
fn shared(xml: &str) -> Vec<String> {
    let mut all = Vec::new();
    let (mut now, mut inside, mut hint) = (String::new(), false, false);
    for token in Xml(xml) {
        match token {
            Token::Open("si", _, true) => all.push(String::new()),
            Token::Open("t", _, empty) => inside = !empty && !hint,
            Token::Open("rPh", _, empty) => hint = !empty,
            Token::Close("rPh") => hint = false,
            Token::Close("t") => inside = false,
            Token::Close("si") => all.push(std::mem::take(&mut now)),
            Token::Text(text) if inside => now += &plain(text),
            _ => {}
        }
    }
    all
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// With this many decimals, if the format says so.
    Plain(Option<usize>),
    Percent(usize),
    Date,
}

/// How a number format shows a number, as far as this matters here.
fn look(id: u32, code: Option<&str>) -> Look {
    let Some(code) = code else {
        return match id {
            1 | 3 => Look::Plain(Some(0)),
            2 | 4 => Look::Plain(Some(2)),
            9 => Look::Percent(0),
            10 => Look::Percent(2),
            14..=22 | 45..=47 => Look::Date,
            _ => Look::Plain(None),
        };
    };
    // Words in quotes and colors in brackets say nothing about it.
    let mut bare = String::new();
    let (mut quoted, mut bracket) = (false, false);
    let mut letters = code.chars();
    while let Some(c) = letters.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' | '_' | '*' => {
                letters.next();
            }
            '[' if !quoted => bracket = true,
            ']' => bracket = false,
            c if !quoted && !bracket => bare.push(c.to_ascii_lowercase()),
            _ => {}
        }
    }
    // The part for positive numbers comes first.
    let first = bare.split(';').next().unwrap_or_default();
    let decimals = first.split_once('.').map_or(0, |(_, after)| {
        let digits = after.chars().take_while(|c| matches!(c, '0' | '#' | '?'));
        digits.count().min(10)
    });
    // Fractions, powers and thousands are shown in full.
    let simple =
        first.contains(['0', '#']) && !first.replace("#,##0", "0").contains(['e', '/', ',']);
    if bare.contains('%') {
        Look::Percent(decimals)
    } else if bare.replace("general", "").contains(['y', 'm', 'd', 'h']) {
        Look::Date
    } else {
        Look::Plain(simple.then_some(decimals))
    }
}

/// The look of each cell style.
fn styles(xml: &str) -> Vec<Look> {
    let mut codes = HashMap::new();
    let mut all = Vec::new();
    let mut cells = false;
    for token in Xml(xml) {
        match token {
            Token::Open("numFmt", tag, _) => {
                let id = attribute(tag, "numFmtId").and_then(|id| id.parse::<u32>().ok());
                if let (Some(id), Some(code)) = (id, attribute(tag, "formatCode")) {
                    codes.insert(id, code);
                }
            }
            Token::Open("cellXfs", ..) => cells = true,
            Token::Close("cellXfs") => cells = false,
            Token::Open("xf", tag, _) if cells => {
                let id = attribute(tag, "numFmtId").and_then(|id| id.parse().ok());
                let id = id.unwrap_or(0);
                all.push(look(id, codes.get(&id).map(String::as_str)));
            }
            _ => {}
        }
    }
    all
}

/// The day that Excel counts as `serial`, with the time if it has one.
fn date(serial: f64, since_1904: bool) -> Option<String> {
    let serial = serial + if since_1904 { 1_462. } else { 0. };
    if !(0. ..2_958_466.).contains(&serial) {
        return None;
    }
    let minutes = (serial * 1_440.).round() as i64;
    let (days, minutes) = (minutes / 1_440, minutes % 1_440);
    let time = format!("{:02}:{:02}", minutes / 60, minutes % 60);
    if days == 0 {
        return Some(time);
    }
    // Excel believes that 1900 was a leap year.
    let days = days - if days > 59 { 25_569 } else { 25_568 };
    // Days since 1970 to a date, after Howard Hinnant.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let year = yoe + era * 400 + i64::from(month <= 2);
    let day = format!("{year:04}-{month:02}-{day:02}");
    Some(if minutes == 0 {
        day
    } else {
        format!("{day} {time}")
    })
}

fn number(text: &str, look: Look, since_1904: bool) -> String {
    let Ok(value) = text.trim().parse::<f64>() else {
        return tidy(text);
    };
    // The file has 0.30000000000000004 where Excel shows 0.3.
    let short = |value: f64| {
        let text = format!("{value:.10}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        if value != 0. && (value.abs() < 1e-9 || value.abs() >= 1e15) {
            format!("{value:e}")
        } else if text == "-0" {
            "0".to_owned()
        } else {
            text.to_owned()
        }
    };
    // A little less than nothing is nothing, and has no sign.
    let fixed = |value: f64, decimals: usize| {
        let text = format!("{value:.decimals$}");
        match text.strip_prefix('-') {
            Some(rest) if rest.chars().all(|c| matches!(c, '0' | '.')) => rest.to_owned(),
            _ => text,
        }
    };
    match look {
        Look::Percent(decimals) => format!("{}%", fixed(value * 100., decimals)),
        Look::Date => date(value, since_1904).unwrap_or_else(|| short(value)),
        Look::Plain(Some(decimals)) => fixed(value, decimals),
        Look::Plain(None) => short(value),
    }
}

/// The column of a cell called `AB12`, counted from 0.
fn column(cell: &str) -> Option<usize> {
    let letters = cell.bytes().take_while(u8::is_ascii_alphabetic);
    let number = letters.fold(0usize, |sum, letter| {
        sum.saturating_mul(26)
            .saturating_add(usize::from(letter.to_ascii_uppercase() - b'A') + 1)
    });
    number.checked_sub(1)
}

/// What a column is called: A to Z, and then AA.
pub(super) fn letters(mut column: usize) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + (column % 26) as u8);
        if column < 26 {
            break;
        }
        column = column / 26 - 1;
    }
    name.reverse();
    String::from_utf8(name).unwrap_or_default()
}

struct Book {
    texts: Vec<String>,
    looks: Vec<Look>,
    since_1904: bool,
}

/// Add the rows of one sheet. False once the table is full.
fn sheet(xml: &str, book: &Book, table: &mut Table) -> bool {
    let mut row = 0;
    let mut cells: Vec<String> = Vec::new();
    let (mut at, mut kind, mut style) = (0, String::new(), 0);
    let (mut value, mut inside) = (String::new(), false);
    for token in Xml(xml) {
        match token {
            Token::Open("row", tag, empty) => {
                let number = attribute(tag, "r").and_then(|r| r.parse().ok());
                row = number.unwrap_or(row + 1);
                cells.clear();
                if empty {
                    continue;
                }
            }
            Token::Open("c", tag, _) => {
                let place = attribute(tag, "r").and_then(|r| column(&r));
                at = place.unwrap_or(cells.len());
                kind = attribute(tag, "t").unwrap_or_default();
                style = attribute(tag, "s")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                value.clear();
            }
            Token::Open("v" | "t", _, empty) => inside = !empty,
            Token::Close("v" | "t") => inside = false,
            Token::Text(text) if inside => value += &plain(text),
            Token::Close("c") if at < COLUMNS && !value.is_empty() => {
                let text = match kind.as_str() {
                    "s" => {
                        let text = value.trim().parse().ok();
                        let text = text.and_then(|i: usize| book.texts.get(i));
                        text.map(|text| tidy(text)).unwrap_or_default()
                    }
                    "b" if value.trim() == "1" => "TRUE".into(),
                    "b" => "FALSE".into(),
                    "" | "n" => {
                        let look = book.looks.get(style).copied().unwrap_or(Look::Plain(None));
                        number(&value, look, book.since_1904)
                    }
                    _ => tidy(&value),
                };
                cells.resize(cells.len().max(at + 1), String::new());
                cells[at] = text;
            }
            // Rows without a value would only be a gap.
            Token::Close("row")
                if !cells.is_empty() && !table.push(row, std::mem::take(&mut cells)) =>
            {
                return false;
            }
            Token::Close("sheetData") => break,
            _ => {}
        }
    }
    true
}

pub(super) fn workbook(file: impl Read + Seek) -> io::Result<Table> {
    let mut archive = Archive::open(file)?;
    let main = archive.text("xl/workbook.xml")?.ok_or_else(broken)?;
    let links = archive.text("xl/_rels/workbook.xml.rels")?;
    let links = links.unwrap_or_default();
    let links: HashMap<_, _> = Xml(&links)
        .filter_map(|token| match token {
            Token::Open("Relationship", tag, _) => {
                Some((attribute(tag, "Id")?, attribute(tag, "Target")?))
            }
            _ => None,
        })
        .collect();
    let mut sheets = Vec::new();
    let mut since_1904 = false;
    for token in Xml(&main) {
        match token {
            Token::Open("workbookPr", tag, _) => {
                let old = attribute(tag, "date1904");
                since_1904 = old.is_some_and(|old| old == "1" || old == "true");
            }
            Token::Open("sheet", tag, _) => {
                // Sheets that Excel hides stay hidden.
                if attribute(tag, "state").is_none_or(|state| state == "visible") {
                    let name = attribute(tag, "name").unwrap_or_default();
                    let target = attribute(tag, "r:id").and_then(|id| links.get(&id).cloned());
                    sheets.extend(target.map(|target| (name, target)));
                }
            }
            _ => {}
        }
    }
    let texts = archive.text("xl/sharedStrings.xml")?.unwrap_or_default();
    let looks = archive.text("xl/styles.xml")?.unwrap_or_default();
    let book = Book {
        texts: shared(&texts),
        looks: styles(&looks),
        since_1904,
    };
    let mut table = Table {
        sheets: sheets.len(),
        ..Table::default()
    };
    let several = sheets.len() > 1;
    for (name, target) in sheets.into_iter().take(SHEETS) {
        let part = match target.strip_prefix('/') {
            Some(whole) => whole.to_owned(),
            None => format!("xl/{target}"),
        };
        // A chart has a sheet of its own without any cells.
        let Some(xml) = archive
            .text(&part)?
            .filter(|_| !part.contains("chartsheets"))
        else {
            continue;
        };
        if several {
            table.rows.push(Row::Sheet(name));
        }
        if !sheet(&xml, &book, &mut table) {
            break;
        }
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::DeflateEncoder, Compression};
    use std::io::{Cursor, Write};

    /// A small ZIP file. Every other part is packed.
    fn zip(parts: &[(&str, &str)]) -> Vec<u8> {
        let (mut file, mut list) = (Vec::new(), Vec::new());
        for (i, (name, text)) in parts.iter().enumerate() {
            let (method, bytes) = if i % 2 == 0 {
                let mut pack = DeflateEncoder::new(Vec::new(), Compression::fast());
                pack.write_all(text.as_bytes()).unwrap();
                (8u16, pack.finish().unwrap())
            } else {
                (0, text.as_bytes().to_vec())
            };
            let start = file.len() as u32;
            let mut common = Vec::new();
            for half in [20u16, 0, method, 0, 0] {
                common.extend(half.to_le_bytes());
            }
            for word in [0u32, bytes.len() as u32, text.len() as u32] {
                common.extend(word.to_le_bytes());
            }
            common.extend((name.len() as u16).to_le_bytes());
            common.extend(0u16.to_le_bytes());
            file.extend(b"PK\x03\x04");
            file.extend(&common);
            file.extend(name.as_bytes());
            file.extend(bytes);
            list.extend(b"PK\x01\x02\x14\x00");
            list.extend(&common);
            list.extend([0; 10]);
            list.extend(start.to_le_bytes());
            list.extend(name.as_bytes());
        }
        let start = file.len() as u32;
        file.extend(&list);
        file.extend(b"PK\x05\x06");
        file.extend([0; 8]);
        file.extend((list.len() as u32).to_le_bytes());
        file.extend(start.to_le_bytes());
        file.extend([0; 2]);
        file
    }

    fn cells(table: &Table) -> Vec<Vec<&str>> {
        let rows = table.rows.iter().map(|row| match row {
            Row::Sheet(name) => vec![name.as_str()],
            Row::Cells(_, cells) => cells.iter().map(String::as_str).collect(),
        });
        rows.collect()
    }

    const BOOK: &str = r#"<workbook xmlns:r="x"><workbookPr/><sheets><sheet name="Costs &amp; more" sheetId="1" r:id="rId1"/><sheet name="Secret" state="hidden" r:id="rId3"/><sheet name="Next" r:id="rId2"/></sheets></workbook>"#;
    const LINKS: &str = r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Target="/xl/worksheets/sheet2.xml" Id="rId2"/><Relationship Id="rId3" Target="worksheets/sheet3.xml"/></Relationships>"#;
    const TEXTS: &str = r#"<sst><si><t>Name</t></si><si><r><t>Rent </t></r><r><t xml:space="preserve">&lt;May&gt;</t></r></si><si><t>東京</t><rPh><t>とうきょう</t></rPh></si></sst>"#;
    const STYLES: &str = r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="d\ mmm\ yyyy"/><numFmt numFmtId="165" formatCode="[Red]&quot;day&quot; 0.00"/></numFmts><cellStyleXfs><xf numFmtId="14"/></cellStyleXfs><cellXfs><xf numFmtId="0"/><xf numFmtId="164"/><xf numFmtId="9"/><xf numFmtId="165"/></cellXfs></styleSheet>"#;
    const FIRST: &str = r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>2</v></c></row><row r="2"/><row r="3"><c r="A3" t="s"><v>1</v></c><c r="B3"><f>1+2</f><v>0.30000000000000004</v></c><c r="C3" s="1"><v>46023</v></c><c r="D3" s="2"><v>0.125</v></c><c r="E3" t="b"><v>1</v></c><c r="F3" s="3"><v>5</v></c><c r="G3" t="inlineStr"><is><t>here</t></is></c></row></sheetData></worksheet>"#;

    #[test]
    fn a_workbook_shows_the_values_that_excel_shows() {
        let file = zip(&[
            ("xl/workbook.xml", BOOK),
            ("xl/_rels/workbook.xml.rels", LINKS),
            ("xl/sharedStrings.xml", TEXTS),
            ("xl/styles.xml", STYLES),
            ("xl/worksheets/sheet1.xml", FIRST),
            (
                "xl/worksheets/sheet2.xml",
                r#"<x:worksheet><x:sheetData><x:row><x:c><x:v>7</x:v></x:c></x:row></x:sheetData></x:worksheet>"#,
            ),
            ("xl/worksheets/sheet3.xml", FIRST),
        ]);
        let table = workbook(Cursor::new(file)).unwrap();
        assert_eq!(
            cells(&table),
            [
                vec!["Costs & more"],
                vec!["Name", "", "東京"],
                vec![
                    "Rent <May>",
                    "0.3",
                    "2026-01-01",
                    "12%",
                    "TRUE",
                    "5.00",
                    "here"
                ],
                vec!["Next"],
                vec!["7"],
            ]
        );
        assert!(matches!(table.rows[2], Row::Cells(3, _)));
        assert_eq!((table.sheets, table.cut), (2, false));
    }

    #[test]
    fn damaged_workbooks_are_refused_and_long_ones_end() {
        for bytes in [&b""[..], b"PK\x05\x06", b"not a workbook at all"] {
            assert!(workbook(Cursor::new(bytes)).is_err());
        }
        let good = zip(&[("xl/workbook.xml", BOOK), ("xl/other", "x")]);
        for length in 0..good.len() {
            assert!(workbook(Cursor::new(&good[..length])).is_err(), "{length}");
        }
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 0xff;
            let _ = workbook(Cursor::new(bad));
        }
        let table = separated(&"a,b\n".repeat(ROWS + 5), false);
        assert_eq!((table.rows.len(), table.cut), (ROWS, true));
    }

    #[test]
    fn values_can_be_apart_in_different_ways() {
        let table = separated(
            "\u{feff}Name;Cost\r\n\"Rent; May\";\"1 \"\"net\"\"\"\r\n",
            false,
        );
        assert_eq!(
            cells(&table),
            [["Name", "Cost"], ["Rent; May", "1 \"net\""]]
        );
        assert_eq!(table.widths, [9, 7]);
        assert_eq!(cells(&separated("a\tb,c", true)), [["a", "b,c"]]);
        assert_eq!(
            cells(&separated("a,\n\nb", false)),
            [vec!["a", ""], vec![""], vec!["b"]]
        );
        assert!(separated("", false).rows.is_empty());
    }

    #[test]
    fn dates_and_columns_count_like_excel() {
        for (serial, text) in [
            (1., "1900-01-01"),
            (59., "1900-02-28"),
            (61., "1900-03-01"),
            (25_569., "1970-01-01"),
            (45_351.5, "2024-02-29 12:00"),
            (0.75, "18:00"),
        ] {
            assert_eq!(date(serial, false).as_deref(), Some(text));
        }
        assert_eq!(date(0., true).as_deref(), Some("1904-01-01"));
        assert_eq!(date(-1., false), None);
        for (at, name) in [(0, "A"), (25, "Z"), (26, "AA"), (701, "ZZ"), (702, "AAA")] {
            assert_eq!(letters(at), name);
            assert_eq!(column(&format!("{name}12")), Some(at));
        }
        for (code, text) in [
            ("0.00%", "267.86%"),
            ("0%", "268%"),
            ("#,##0.00;[Red]-#,##0.00", "2.68"),
            ("0", "3"),
            ("General", "2.6786"),
            ("0.0,", "2.6786"),
            ("# ?/?", "2.6786"),
            ("0.00E+00", "2.6786"),
            ("@", "2.6786"),
        ] {
            assert_eq!(
                number("2.6786", look(200, Some(code)), false),
                text,
                "{code}"
            );
        }
        assert_eq!(number("-0.001", Look::Plain(Some(2)), false), "0.00");
        assert_eq!(number("-0.0001", Look::Percent(0), false), "0%");
        assert_eq!(number("-0.01", Look::Plain(Some(2)), false), "-0.01");
        assert_eq!(number("0.266666", look(10, None), false), "26.67%");
        assert_eq!(number("1e20", Look::Plain(None), false), "1e20");
        assert_eq!(number("-0", Look::Plain(None), false), "0");
    }
}
