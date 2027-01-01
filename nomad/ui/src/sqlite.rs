// SPDX-License-Identifier: Apache-2.0
//! Reads columns of text out of one table of an SQLite database, and knows no more of
//! SQLite than that takes. It is here for the Supernote software's list of what is locked and
//! the password it is locked with (see `lock`). It only reads, and only bytes that it is
//! handed: it opens no file, takes no lock, makes no `-journal` or `-shm`, moves nothing from
//! the log into the database.
//!
//! What it knows (sqlite.org/fileformat2.html): the header on page 1; the list of tables on
//! page 1, for the table's top page and the order of its columns; a table's pages, those that
//! hold rows and those that point to other pages, and the overflow pages of a long row; a
//! row's record; and the write-ahead log (`-wal`), whose pages stand for the database
//! file's. Of the log it takes what SQLite takes when it reads one afresh: frames from the
//! top, each with the salts of the log's header and with the checksum that follows from all
//! before it, up to the last one that ends a commit. What lies after that is of a commit
//! that never ended, or is left from an earlier round of the log, and does not count.
//!
//! Anything else is an error, and the caller is to take an error for "cannot say": text
//! that is not UTF-8, a table without a rowid, pages that are cut off or point in circles.

use std::{cell::Cell, collections::HashMap};

/// What was wrong, for the log.
type Fault = &'static str;

const SHORT: Fault = "cut short";

fn part(bytes: &[u8], at: usize, length: usize) -> Result<&[u8], Fault> {
    at.checked_add(length).and_then(|end| bytes.get(at..end)).ok_or(SHORT)
}

/// The number in `length` bytes (8 at most) at `at`, the highest first.
fn number(bytes: &[u8], at: usize, length: usize) -> Result<u64, Fault> {
    Ok(part(bytes, at, length)?.iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte)))
}

/// A number in SQLite's 1 to 9 bytes at `at`, and where the next thing starts.
fn varint(bytes: &[u8], at: usize) -> Result<(u64, usize), Fault> {
    let mut value = 0;
    for (count, byte) in part(bytes, at, 9.min(bytes.len().saturating_sub(at)))?.iter().enumerate() {
        if count == 8 {
            return Ok((value << 8 | u64::from(*byte), at + 9));
        }
        value = value << 7 | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Ok((value, at + count + 1));
        }
    }
    Err(SHORT)
}

/// The log's running checksum after `bytes` (whole pairs of 32-bit words; `big`: highest byte first).
fn checksum(big: bool, (mut first, mut second): (u32, u32), bytes: &[u8]) -> (u32, u32) {
    for pair in bytes.as_chunks::<8>().0 {
        let word = |at: usize| {
            let word = [pair[at], pair[at + 1], pair[at + 2], pair[at + 3]];
            if big { u32::from_be_bytes(word) } else { u32::from_le_bytes(word) }
        };
        first = first.wrapping_add(word(0)).wrapping_add(second);
        second = second.wrapping_add(word(4)).wrapping_add(first);
    }
    (first, second)
}

/// The pages that the log has newer than the database file, by their numbers, and the size
/// of a page as the log has it. A log that SQLite would take for empty has none: too short
/// for a header, or a header that is not one or whose checksum is wrong.
fn newer(log: &[u8]) -> Result<(usize, HashMap<u32, &[u8]>), Fault> {
    let mut pages = HashMap::new();
    let Ok(head) = part(log, 0, 32) else { return Ok((0, pages)) };
    let word = |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let (magic, size) = (word(0), word(8) as usize);
    let big = magic & 1 == 1;
    let mut sum = checksum(big, (0, 0), &head[..24]);
    if magic & !1 != 0x377f_0682 || !size.is_power_of_two() || !(512..=65536).contains(&size) || sum != (word(24), word(28)) {
        return Ok((0, pages));
    }
    if word(4) != 3_007_000 {
        return Err("a write-ahead log of a kind that is not known here");
    }
    // The pages of a commit count once its last frame, which says how large the database is
    // after it, was found whole.
    let mut waiting = Vec::new();
    for frame in log[32..].chunks_exact(24 + size) {
        let (about, page) = frame.split_at(24);
        let page_number = number(about, 0, 4)? as u32;
        sum = checksum(big, checksum(big, sum, &about[..8]), page);
        if page_number == 0 || about[8..16] != head[16..24] || about[16..20] != sum.0.to_be_bytes() || about[20..24] != sum.1.to_be_bytes() {
            break;
        }
        waiting.push((page_number, page));
        if number(about, 4, 4)? != 0 {
            pages.extend(waiting.drain(..));
        }
    }
    Ok((size, pages))
}

/// One value of a row.
enum Value<'a> {
    Nothing,
    Number(i64),
    Text(&'a [u8]),
    Other,
}

/// What a row's `record` has in the column at `place`, counted from 0. A row written before
/// the table got the column has nothing there.
fn value(record: &[u8], place: usize) -> Result<Value<'_>, Fault> {
    // First the kinds of all its values, then the values.
    let (kinds, mut at) = varint(record, 0)?;
    let kinds = usize::try_from(kinds).map_err(|_| SHORT)?;
    let mut data = kinds;
    for column in 0.. {
        if at >= kinds {
            break;
        }
        let (kind, next) = varint(record, at)?;
        let length = match kind {
            0 | 8 | 9 => 0,
            1..=4 => kind as usize,
            5 => 6,
            6 | 7 => 8,
            10 | 11 => return Err("a value of a kind that is not known here"),
            _ => usize::try_from((kind - 12) / 2).map_err(|_| SHORT)?,
        };
        if column == place {
            return Ok(match kind {
                0 => Value::Nothing,
                8 | 9 => Value::Number(kind as i64 - 8),
                // Whole numbers have a sign: the first bit of the first byte.
                1..=6 => Value::Number((number(record, data, length)? << (64 - 8 * length)) as i64 >> (64 - 8 * length)),
                kind if kind >= 13 && kind % 2 == 1 => Value::Text(part(record, data, length)?),
                _ => Value::Other,
            });
        }
        (at, data) = (next, data.checked_add(length).ok_or(SHORT)?);
    }
    Ok(Value::Nothing)
}

/// Where `column` stands among the columns that a table's `CREATE TABLE` text names, counted
/// from 0: a row's record has its values in that order.
// shortcut: comments in the text and generated columns (which take a place in the text and
// none in a record) are not known here; Room writes neither. Learn them if a table's text
// ever has them.
//
// What the table says of itself as a whole (`PRIMARY KEY (a, b)`) is no column, and a column
// added later stands after it in the text.
fn place(sql: &str, column: &str) -> Option<usize> {
    let list = sql.split_once('(')?.1;
    let (mut deep, mut quote, mut from, mut pieces) = (0, None, 0, Vec::new());
    for (at, letter) in list.char_indices() {
        match (quote, letter) {
            (Some(end), _) if letter == end => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quote = Some(letter),
            (None, '[') => quote = Some(']'),
            (None, '(') => deep += 1,
            (None, ',' | ')') if deep == 0 => {
                pieces.push(&list[from..at]);
                from = at + 1;
                if letter == ')' {
                    break;
                }
            }
            (None, ')') => deep -= 1,
            _ => {}
        }
    }
    fn name(piece: &str) -> Option<&str> {
        let piece = piece.trim_start();
        match piece.chars().next()? {
            quote @ ('\'' | '"' | '`') => piece[1..].split(quote).next(),
            '[' => piece[1..].split(']').next(),
            _ => piece.split(|letter: char| letter.is_whitespace() || letter == '(').next().filter(|word| !["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN"].iter().any(|rule| rule.eq_ignore_ascii_case(word))),
        }
    }
    pieces.into_iter().filter_map(name).position(|name| name.eq_ignore_ascii_case(column))
}

/// A database as it stands with its log: the file's pages and the newer ones.
struct Database<'a> {
    main: &'a [u8],
    newer: HashMap<u32, &'a [u8]>,
    /// The bytes of a page, and how many of them hold something.
    size: usize,
    usable: usize,
    /// How many pages may still be asked for: more than there are means a circle.
    left: Cell<usize>,
}

impl<'a> Database<'a> {
    fn page(&self, page_number: u64) -> Result<&'a [u8], Fault> {
        self.left.set(self.left.get().checked_sub(1).ok_or("pages that point in circles")?);
        let page_number = u32::try_from(page_number).map_err(|_| SHORT)?;
        if let Some(page) = self.newer.get(&page_number) {
            return Ok(page);
        }
        let before = (page_number as usize).checked_sub(1).ok_or("a page that is not there")?;
        part(self.main, before.checked_mul(self.size).ok_or(SHORT)?, self.size)
    }

    /// The record of every row of the table whose top page is `top`, in the table's order.
    fn rows(&self, top: u64, deep: u8, records: &mut Vec<Vec<u8>>) -> Result<(), Fault> {
        let page = self.page(top)?;
        // Page 1 begins with the database's header.
        let head = if top == 1 { 100 } else { 0 };
        let (kind, cells) = (number(page, head, 1)?, number(page, head + 3, 2)? as usize);
        let cell = |count: usize, head_length: usize| number(page, head + head_length + 2 * count, 2).map(|at| at as usize);
        match kind {
            // Rows: the record's length, the row's number, the record.
            0x0d => {
                for count in 0..cells {
                    let (length, at) = varint(page, cell(count, 8)?)?;
                    let (_row, at) = varint(page, at)?;
                    records.push(self.record(page, at, length)?);
                }
            }
            // Pointers to the pages below, and one more for what comes after the last of them.
            0x05 if deep < 32 => {
                for count in 0..cells {
                    self.rows(number(page, cell(count, 12)?, 4)?, deep + 1, records)?;
                }
                self.rows(number(page, head + 8, 4)?, deep + 1, records)?;
            }
            _ => return Err("a page that is not a table's"),
        }
        Ok(())
    }

    /// The record of `length` bytes that begins at `at` in `page` and, if it is too long for
    /// the page, goes on in a chain of overflow pages.
    fn record(&self, page: &[u8], at: usize, length: u64) -> Result<Vec<u8>, Fault> {
        let length = usize::try_from(length).ok().filter(|length| *length <= self.main.len() + self.newer.len() * self.size).ok_or(SHORT)?;
        let (usable, most) = (self.usable, self.usable - 35);
        let here = if length <= most {
            length
        } else {
            let least = (usable - 12) * 32 / 255 - 23;
            Some(least + (length - least) % (usable - 4)).filter(|fit| *fit <= most).unwrap_or(least)
        };
        let mut record = part(page, at, here)?.to_vec();
        let mut next = if here < length { number(page, at + here, 4)? } else { 0 };
        while record.len() < length {
            let page = self.page(next)?;
            record.extend_from_slice(part(page, 4, (length - record.len()).min(usable - 4))?);
            next = number(page, 0, 4)?;
        }
        Ok(record)
    }
}

/// The text in `columns` of every row of `table`, in the table's order; `None` where a row has
/// nothing (NULL). `main` is the database's file as it was read, `log` its write-ahead log
/// (the file with `-wal` after the name), empty if there is none.
pub fn texts<const N: usize>(main: &[u8], log: &[u8], table: &str, columns: [&str; N]) -> Result<Vec<[Option<String>; N]>, Fault> {
    let (mut size, newer) = newer(log)?;
    let stated = |page: &[u8]| number(page, 16, 2).map(|size| if size == 1 { 65536 } else { size as usize });
    if newer.is_empty() {
        size = stated(main)?;
    }
    if !size.is_power_of_two() || size < 512 {
        return Err("no page size");
    }
    let pages = main.len() / size + newer.len();
    let mut database = Database { main, newer, size, usable: size, left: Cell::new(2 * pages + 2) };
    let first = database.page(1)?;
    if !first.starts_with(b"SQLite format 3\0") || stated(first)? != size {
        return Err("not an SQLite database");
    }
    // What a reader has to know to read it (2: with a log), how a page is divided, the text.
    if first[19] > 2 || first[21..24] != [64, 32, 32] || usize::from(first[20]) > size - 480 {
        return Err("an SQLite database of a kind that is not known here");
    }
    if number(first, 56, 4)? != 1 {
        return Err("text that is not UTF-8");
    }
    database.usable = size - usize::from(first[20]);

    // The list of tables: what it is, its name, the table it belongs to, its top page, its text.
    let (mut tables, mut rows) = (Vec::new(), Vec::new());
    database.rows(1, 0, &mut tables)?;
    for about in &tables {
        if let (Value::Text(b"table"), Value::Text(name), Value::Number(top), Value::Text(sql)) = (value(about, 0)?, value(about, 1)?, value(about, 3)?, value(about, 4)?) {
            if name.eq_ignore_ascii_case(table.as_bytes()) {
                let sql = std::str::from_utf8(sql).unwrap_or_default();
                let mut places = [0; N];
                for (at, column) in places.iter_mut().zip(columns) {
                    *at = place(sql, column).ok_or("the table has no such column")?;
                }
                database.rows(u64::try_from(top).map_err(|_| SHORT)?, 0, &mut rows)?;
                return rows.iter().map(|row| {
                    let mut texts = [const { None }; N];
                    for (text, place) in texts.iter_mut().zip(places) {
                        *text = match value(row, place)? {
                            Value::Text(text) => Some(String::from_utf8(text.to_vec()).map_err(|_| "text that is not UTF-8")?),
                            Value::Nothing => None,
                            _ => return Err("a value that is not text"),
                        };
                    }
                    Ok(texts)
                }).collect();
            }
        }
    }
    Err("no such table")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made by `fixtures/make.py`, which says what is in each.
    const JOURNAL: &[u8] = include_bytes!("../fixtures/journal.db");
    const WAL: (&[u8], &[u8]) = (include_bytes!("../fixtures/wal.db"), include_bytes!("../fixtures/wal.db-wal"));
    const DELETED: (&[u8], &[u8]) = (include_bytes!("../fixtures/wal-deleted.db"), include_bytes!("../fixtures/wal-deleted.db-wal"));
    const STALE: (&[u8], &[u8]) = (include_bytes!("../fixtures/wal-stale.db"), include_bytes!("../fixtures/wal-stale.db-wal"));

    fn column(main: &[u8], log: &[u8], table: &str, column: &str) -> Result<Vec<String>, Fault> {
        Ok(texts(main, log, table, [column])?.into_iter().flatten().flatten().collect())
    }

    fn paths(main: &[u8], log: &[u8]) -> Result<Vec<String>, Fault> {
        column(main, log, "encryption_file", "path")
    }

    fn notes(names: &[&str]) -> Result<Vec<String>, Fault> {
        Ok(names.iter().map(|name| format!("/storage/emulated/0/Note/{name}.note")).collect())
    }

    fn holds(bytes: &[u8], word: &str) -> bool {
        bytes.windows(word.len()).any(|window| window == word.as_bytes())
    }

    #[test]
    fn the_rows_of_a_database_without_a_log() {
        // Not the row without a path, and not the deleted row, whose letters are still in the file.
        assert_eq!(paths(JOURNAL, &[]).unwrap(), ["/storage/emulated/0/Note/Diary.note", "/storage/emulated/0/Document/Private", "/sdcard/Document/Letter.pdf", "/storage/1234-5678/Note/Card.note"]);
        assert!(holds(JOURNAL, "Note/Unlocked.note"));
        // Another column, found by its name; the row's number is not kept in the record.
        assert_eq!(column(JOURNAL, &[], "ENCRYPTION_FILE", "suffix").unwrap(), ["note", "", "pdf", "note", "note"]);
        assert_eq!(column(JOURNAL, &[], "encryption_file", "id"), Ok(vec![]));
        // Two columns stay side by side, also where a row has nothing in one of them.
        let both = texts(JOURNAL, &[], "encryption_file", ["suffix", "path"]).unwrap();
        assert!(both[2] == [Some("pdf".into()), Some("/sdcard/Document/Letter.pdf".into())] && both[3] == [Some("note".into()), None]);
        assert_eq!(column(JOURNAL, &[], "sqlite_sequence", "seq"), Err("a value that is not text"));
        assert_eq!(column(JOURNAL, &[], "encryption_file", "colour"), Err("the table has no such column"));
        assert_eq!(column(JOURNAL, &[], "other", "path"), Err("no such table"));
    }

    #[test]
    fn rows_that_are_only_in_the_log_count() {
        assert_eq!(paths(WAL.0, WAL.1), notes(&["Diary"]));
        // The file alone does not even have the table yet.
        assert!(paths(WAL.0, &[]).is_err());
    }

    #[test]
    fn a_row_deleted_in_the_log_is_gone() {
        assert_eq!(paths(DELETED.0, DELETED.1), notes(&["Diary", "Plans", "Letters"]));
        assert_eq!(paths(DELETED.0, &[]), notes(&["Diary", "Unlocked", "Plans"]));
        // A log that stops in the middle of a commit counts up to the commit before.
        let cut = &DELETED.1[..DELETED.1.len() - 4096];
        assert_eq!(paths(DELETED.0, cut), notes(&["Diary", "Plans"]));
    }

    #[test]
    fn frames_left_from_an_earlier_round_of_the_log_do_not_count() {
        // They are there, with the row that was deleted since; only the first frame is of this round.
        assert_eq!(STALE.1.len(), 32 + 9 * (24 + 4096));
        assert!(holds(&STALE.1[32 + 24 + 4096..], "Note/Unlocked.note") && !holds(&STALE.1[..32 + 24 + 4096], "Note/Unlocked.note"));
        assert_eq!(paths(STALE.0, STALE.1), notes(&["Diary", "Plans"]));
        assert_eq!(paths(STALE.0, &[]), notes(&["Diary", "Unlocked", "Plans"]));
    }

    #[test]
    fn a_frame_with_a_wrong_checksum_or_salt_ends_the_log() {
        // One changed byte in the second frame's page: the first commit still counts, the second does not.
        let mut log = DELETED.1.to_vec();
        log[32 + 24 + 4096 + 24 + 4000] ^= 1;
        assert_eq!(paths(DELETED.0, &log), notes(&["Diary", "Plans"]));
        // Another salt in the second frame, which no checksum covers: the same.
        let mut salted = DELETED.1.to_vec();
        salted[32 + 24 + 4096 + 8] ^= 1;
        assert_eq!(paths(DELETED.0, &salted), notes(&["Diary", "Plans"]));
        // In the first frame's: nothing of the log counts.
        log[32 + 24 + 4000] ^= 1;
        assert_eq!(paths(DELETED.0, &log), notes(&["Diary", "Unlocked", "Plans"]));
        // A header that SQLite would not take makes an empty log; one of another version cannot be read.
        let mut log = DELETED.1.to_vec();
        log[13] ^= 1;
        assert_eq!(paths(DELETED.0, &log), notes(&["Diary", "Unlocked", "Plans"]));
        assert_eq!(paths(DELETED.0, &log[..20]), notes(&["Diary", "Unlocked", "Plans"]));
        let mut log = DELETED.1.to_vec();
        log[4..8].copy_from_slice(&3_007_001u32.to_be_bytes());
        let sum = checksum(false, (0, 0), &log[..24]);
        log[24..28].copy_from_slice(&sum.0.to_be_bytes());
        log[28..32].copy_from_slice(&sum.1.to_be_bytes());
        assert!(paths(DELETED.0, &log).is_err());
    }

    #[test]
    fn a_path_too_long_for_its_page_is_read_whole() {
        let long = format!("/storage/emulated/0/Note/{}.note", "long ".repeat(1800));
        assert_eq!(paths(include_bytes!("../fixtures/overflow.db"), &[]).unwrap(), ["/storage/emulated/0/Note/Diary.note", &long, "/storage/emulated/0/Note/Plans.note"]);
    }

    #[test]
    fn a_table_of_many_pages_is_read_in_its_order() {
        let books: Vec<String> = (0..100).map(|book| format!("/storage/emulated/0/Note/Book {book:03}.note")).collect();
        assert_eq!(paths(include_bytes!("../fixtures/interior.db"), &[]).unwrap(), books);
    }

    #[test]
    fn what_cannot_be_read_is_an_error() {
        assert_eq!(paths(include_bytes!("../fixtures/corrupt.db"), &[]), Err("a page that is not a table's"));
        assert_eq!(paths(include_bytes!("../fixtures/utf16.db"), &[]), Err("text that is not UTF-8"));
        assert!(paths(&[], &[]).is_err() && paths(b"SQLite format 3\0", &[]).is_err() && paths(&[0; 4096], &[]).is_err());
        // Cut off anywhere, or with any one page wiped: an error or the rows that are left
        // whole, never a wrong row and never a crash.
        let whole = paths(JOURNAL, &[]).unwrap();
        for end in (0..JOURNAL.len()).step_by(97) {
            assert!(paths(&JOURNAL[..end], &[]).map_or(true, |rows| end > 2 * 4096 && rows == whole), "{end}");
        }
        for page in 0..3 {
            let mut wiped = JOURNAL.to_vec();
            wiped[page * 4096..(page + 1) * 4096].fill(0);
            assert!(paths(&wiped, &[]).map_or(true, |rows| rows == whole), "{page}");
        }
        // A page that points to itself.
        let mut circle = include_bytes!("../fixtures/interior.db").to_vec();
        let top = 512 * (circle[100 + 8..100 + 12].iter().fold(0, |sum, byte| sum << 8 | *byte as usize) - 1);
        assert_eq!((circle[100], circle[top]), (5, 13));
        circle.copy_within(100..112, top);
        circle[top + 3..top + 5].fill(0);
        circle[top + 8..top + 12].copy_from_slice(&((top / 512 + 1) as u32).to_be_bytes());
        assert!(paths(&circle, &[]).is_err());
    }

    #[test]
    fn the_place_of_a_column_is_read_from_the_tables_text() {
        let room = "CREATE TABLE `encryption_file` (`id` INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, `path` TEXT, `suffix` TEXT, `password` TEXT)";
        assert_eq!((place(room, "id"), place(room, "path"), place(room, "password"), place(room, "text")), (Some(0), Some(1), Some(3), None));
        // Other ways to write names, commas that divide nothing, a column added later.
        let other = "CREATE TABLE t (\"a,b\" NUMERIC(5,2) DEFAULT (1,2), [c d] TEXT CHECK (c IN ('x,y', ')')), Path TEXT, PRIMARY KEY (path), late TEXT)";
        assert_eq!((place(other, "a,b"), place(other, "c d"), place(other, "path"), place(other, "late"), place(other, "primary")), (Some(0), Some(1), Some(2), Some(3), None));
        assert_eq!(place("CREATE TABLE t", "path"), None);
    }

    #[test]
    fn numbers_are_read_as_sqlite_writes_them() {
        assert_eq!((varint(&[0x7f], 0), varint(&[0x81, 0x00, 9], 0), varint(&[0xff; 9], 0)), (Ok((127, 1)), Ok((128, 2)), Ok((u64::MAX, 9))));
        assert_eq!((varint(&[0x81], 0), varint(&[], 0), varint(&[1], 5)), (Err(SHORT), Err(SHORT), Err(SHORT)));
        // A record: nothing, -2 in one byte, 1 without bytes, 300 in two, "ab", and no sixth value.
        let record = [6, 0, 1, 9, 2, 17, 0xfe, 0x01, 0x2c, b'a', b'b'];
        let read = |place| match value(&record, place) {
            Ok(Value::Nothing) => "nothing".to_string(),
            Ok(Value::Number(number)) => number.to_string(),
            Ok(Value::Text(text)) => String::from_utf8_lossy(text).into_owned(),
            Ok(Value::Other) => "other".to_string(),
            Err(fault) => fault.to_string(),
        };
        assert_eq!([0, 1, 2, 3, 4, 5].map(read), ["nothing", "-2", "1", "300", "ab", "nothing"]);
    }
}
