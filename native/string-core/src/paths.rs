//! JavaScript sorts and slices front-coded paths in UTF-16 code units.

use crate::data::text;
use std::collections::HashMap;

pub(crate) type Entry = (usize, String, usize);

pub(crate) fn compress<'a>(
    ids: impl Iterator<Item = &'a str>,
) -> (Vec<Entry>, HashMap<&'a str, i64>) {
    let mut unique: Vec<_> = ids.collect();
    // UTF-8 and UTF-16 sort ordinary BMP characters in the same order.
    // Supplementary characters can sort before U+E000 in UTF-16, and the
    // internal NUL escapes represent raw Windows code units.
    let plain = unique.iter().all(|s| s.bytes().all(|b| b != 0 && b < 0xf0));
    if plain {
        unique.sort_unstable();
    } else {
        unique.sort_unstable_by(|a, b| {
            if a.contains('\0') || b.contains('\0') {
                text::units(a).cmp(&text::units(b))
            } else {
                a.encode_utf16().cmp(b.encode_utf16())
            }
        });
    }
    unique.dedup();
    let mut entries = Vec::with_capacity(unique.len());
    let mut indices = HashMap::with_capacity(unique.len());
    if plain && unique.iter().all(|s| s.is_ascii()) {
        let mut prev = "";
        for id in unique {
            indices.insert(id, entries.len() as i64);
            let (front, back) = common_ends(id.as_bytes(), prev.as_bytes());
            entries.push((front, id[front..id.len() - back].to_owned(), back));
            prev = id;
        }
        return (entries, indices);
    }
    let mut prev = Vec::new();
    let mut s = Vec::new();
    for id in unique {
        indices.insert(id, entries.len() as i64);
        if id.contains('\0') {
            s = text::units(id);
        } else {
            s.clear();
            s.extend(id.encode_utf16());
        }
        let (front, back) = common_ends(&s, &prev);
        entries.push((front, text::from_units(&s[front..s.len() - back]), back));
        std::mem::swap(&mut prev, &mut s);
    }
    (entries, indices)
}

fn common_ends<T: Eq>(s: &[T], prev: &[T]) -> (usize, usize) {
    let front = s.iter().zip(prev).take_while(|(a, b)| a == b).count();
    let back = s[front..]
        .iter()
        .rev()
        .zip(prev[front..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (front, back)
}

pub(crate) fn expand(entries: Vec<serde_json::Value>) -> Vec<Option<String>> {
    let mut previous = Some(Vec::new());
    entries
        .into_iter()
        .map(|row| {
            previous = (|| {
                let (front, middle, back): Entry = serde_json::from_value(row).ok()?;
                // A self-contained entry starts a new chain even after a damaged row.
                let prev = if front == 0 && back == 0 {
                    &[][..]
                } else {
                    previous.as_deref()?
                };
                if front > prev.len() || back > prev.len() - front {
                    return None;
                }
                let mut next = Vec::with_capacity(front + middle.len() + back);
                next.extend_from_slice(&prev[..front]);
                if middle.contains('\0') {
                    next.extend(text::units(&middle));
                } else {
                    next.extend(middle.encode_utf16());
                }
                next.extend_from_slice(&prev[prev.len() - back..]);
                Some(next)
            })();
            previous.as_deref().map(text::from_units)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_paths_keep_windows_order_offsets_and_duplicates() {
        let lone = text::from_units(&[0x0044, 0xd812, 0x0061]);
        for paths in [
            vec![
                "", "file", "folder", "folder1", "file", "files", "abc.mp3", "def.mp3",
            ],
            vec!["é", "ネコ", "猫", "猫1", "A", "Ê", "猫1", "\u{e500}"],
            vec!["a🎵", "a🎶", "a\u{e000}", "a𐀀", "a🎵", "b𐀀", "b\u{ffff}"],
            vec![&lone, "\0\0", "a\0\0", "A", "🎵", "a\0\0", "\u{e000}"],
        ] {
            let (actual, indices) = compress(paths.iter().copied());
            let mut expected = paths.clone();
            expected.sort_unstable_by_key(|s| text::units(s));
            expected.dedup();
            let mut prev = Vec::new();
            for (i, path) in expected.iter().enumerate() {
                let u = text::units(path);
                let left = u.iter().zip(&prev).take_while(|(a, b)| a == b).count();
                let right = u[left..]
                    .iter()
                    .rev()
                    .zip(prev[left..].iter().rev())
                    .take_while(|(a, b)| a == b)
                    .count();
                assert_eq!(
                    actual[i],
                    (left, text::from_units(&u[left..u.len() - right]), right)
                );
                assert_eq!(indices[path], i as i64);
                prev = u;
            }
            let restored = expand(actual.iter().map(|e| serde_json::json!(e)).collect());
            for id in paths {
                assert_eq!(restored[indices[id] as usize].as_deref(), Some(id));
            }
        }
    }
}
