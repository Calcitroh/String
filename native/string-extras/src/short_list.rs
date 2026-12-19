//! Compact arrays in the on-disk audio and tag caches. Most entries have
//! one to three labels. JSON does not include an element count, so the
//! default Vec reader reserves four slots, often more than the list needs.

use serde::{
    Deserialize, Deserializer,
    de::{SeqAccess, Visitor},
};
use std::{borrow::Cow, fmt, marker::PhantomData};

pub(crate) struct ShortList<T>(pub Vec<T>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for ShortList<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Values<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Values<T> {
            type Value = ShortList<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let Some(a) = seq.next_element()? else {
                    return Ok(ShortList(Vec::new()));
                };
                let Some(b) = seq.next_element()? else {
                    return Ok(ShortList(vec![a]));
                };
                let Some(c) = seq.next_element()? else {
                    return Ok(ShortList(vec![a, b]));
                };
                let Some(d) = seq.next_element()? else {
                    return Ok(ShortList(vec![a, b, c]));
                };
                // Older entries and future writers may contain more.
                let mut values = vec![a, b, c, d];
                while let Some(value) = seq.next_element()? {
                    values.push(value);
                }
                Ok(ShortList(values.into_boxed_slice().into_vec()))
            }
        }
        d.deserialize_seq(Values(PhantomData))
    }
}

pub(crate) fn read_cow<'a, 'de, T, D>(d: D) -> Result<Cow<'a, [T]>, D::Error>
where
    T: Deserialize<'de> + Clone,
    D: Deserializer<'de>,
{
    Ok(Cow::Owned(ShortList::deserialize(d)?.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_arrays_keep_all_entries_in_order_with_no_spare_slots() {
        for len in 0..=48 {
            let items: Vec<_> = (0..len)
                .map(|i| format!("Écho 日本語 \"{}\"", i % 4))
                .collect();
            let bytes = serde_json::to_vec(&items).unwrap();
            let ShortList(copy) = serde_json::from_slice::<ShortList<String>>(&bytes).unwrap();
            assert_eq!(items, copy);
            assert_eq!(copy.capacity(), copy.len());
            let values = items
                .iter()
                .enumerate()
                .map(|(n, s)| (s.clone(), n as f32 / 64.))
                .collect::<Vec<_>>();
            let bytes = serde_json::to_vec(&values).unwrap();
            let ShortList(tuples) =
                serde_json::from_slice::<ShortList<(String, f32)>>(&bytes).unwrap();
            assert_eq!(values, tuples);
            assert_eq!(tuples.capacity(), tuples.len());
        }
    }

    #[test]
    fn truncated_or_invalid_entries_still_fail_the_strict_reader() {
        for text in [
            "null",
            "{}",
            r#""one""#,
            "[1,2,3,]",
            "[1,2",
            r#"[1,2,3,4,"x"]"#,
        ] {
            assert!(serde_json::from_str::<ShortList<u16>>(text).is_err());
        }
    }
}
